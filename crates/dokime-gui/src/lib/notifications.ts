/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Durable, Paged Notification History And Toast Delivery.
 */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
import * as sonner from "svelte-sonner";
import type { ExternalToast } from "svelte-sonner";

// Local Imports
import { type FailureContext, forgetFailures, routeFailure } from "./failure-routing";
import NotificationToast from "../features/notifications/NotificationToast.svelte";
import { failureOf, type NotificationFailure, remember } from "./notification-details";

/* === Re-Exports === */

/* === Constants === */

const PAGE_SIZE = 25;
const delivered = new Set<string>();

const listeners = new Set<() => void>();

const detailsListeners = new Set<() => void>();

let selectedNotification: NotificationRecord | null = null;

let database: Promise<IDBDatabase> | undefined;

let summary: Summary = { count: 0, unread: 0, revision: 0 };

let refreshing: Promise<void> | undefined;

let dirty = false;

export const toast = {
  error: (failure: NotificationFailure, options?: NotificationOptions) => publish("error", failure.title, { ...options, failure }),
  info: (title: string, options?: NotificationOptions) => publish("info", title, options),
  success: (title: string, options?: NotificationOptions) => publish("success", title, options),
  warning: (title: string, options?: NotificationOptions) => publish("warning", title, options),
};

/* === Types === */

export type NotificationTone = "error" | "info" | "success" | "warning";

export type NotificationRecord = {
  id: string;
  at: number;
  source: string;
  title: string;
  description?: string;
  pluginSettings?: string;
  missingSecret?: string;
  consequences?: string[];
  failure?: NotificationFailure;
  tone: NotificationTone;
  unread: 0 | 1;
};

export type NotificationCursor = Pick<NotificationRecord, "at" | "id">;

export type NotificationPage = { records: NotificationRecord[]; older: boolean; newer: boolean };

type NotificationOptions = Omit<ExternalToast<typeof NotificationToast>, "description" | "component" | "componentProps"> & {
  description?: string | null;
  source?: string;
  pluginSettings?: string;
  missingSecret?: string;
  consequences?: string[];
  failure?: NotificationFailure;
  context?: FailureContext;
};

type Summary = { count: number; unread: number; revision: number; error?: NotificationFailure };

/* === Classes === */

/* === Public Functions === */

export function openNotificationDetails(record: NotificationRecord | null): void {
  selectedNotification = record;
  for (const listener of detailsListeners) listener();
}

export function getNotificationDetails(): NotificationRecord | null {
  return selectedNotification;
}

export async function recordNotification(record: NotificationRecord): Promise<void> {
  const connection = await open();
  const transaction = connection.transaction("notifications", "readwrite");
  transaction.objectStore("notifications").put(record);
  await completed(transaction);
  await refresh();
}

export async function notificationPage(from?: NotificationCursor, direction: "older" | "newer" = "older"): Promise<NotificationPage> {
  const connection = await open();
  const transaction = connection.transaction("notifications", "readonly");
  const index = transaction.objectStore("notifications").index("order");
  const boundary = from ? [from.at, from.id] : undefined;
  const range = boundary
    ? direction === "older"
      ? IDBKeyRange.upperBound(boundary, true)
      : IDBKeyRange.lowerBound(boundary, true)
    : undefined;
  const request = index.openCursor(range, direction === "older" ? "prev" : "next");
  // The Lookahead Row Answers the Paging Direction; One Key Lookup Past the First Row Answers the Other.
  const rows = new Promise<{ records: NotificationRecord[]; ahead: boolean; behind: boolean }>((resolve, reject) => {
    const records: NotificationRecord[] = [];
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const cursor = request.result;
      if (cursor && records.length < PAGE_SIZE) {
        records.push(cursor.value as NotificationRecord);
        cursor.continue();
        return;
      }
      const first = records[0];
      if (!first) {
        resolve({ records, ahead: false, behind: false });
        return;
      }
      const edge = [first.at, first.id];
      const behind = index.getKey(direction === "older" ? IDBKeyRange.lowerBound(edge, true) : IDBKeyRange.upperBound(edge, true));
      behind.onerror = () => reject(behind.error);
      behind.onsuccess = () => resolve({ records, ahead: cursor !== null, behind: behind.result !== undefined });
    };
  });
  const [{ records, ahead, behind }] = await Promise.all([rows, completed(transaction)]);
  if (direction === "older") return { records, older: ahead, newer: behind };
  return { records: records.reverse(), older: behind, newer: ahead };
}

export async function markNotificationsRead(): Promise<void> {
  const connection = await open();
  const transaction = connection.transaction("notifications", "readwrite");
  const request = transaction.objectStore("notifications").index("unread").openCursor(IDBKeyRange.only(1));
  request.onsuccess = () => {
    const cursor = request.result;
    if (!cursor) return;
    cursor.update({ ...cursor.value, unread: 0 });
    cursor.continue();
  };
  await completed(transaction);
  await refresh();
}

export async function clearNotifications(): Promise<void> {
  const connection = await open();
  const transaction = connection.transaction("notifications", "readwrite");
  transaction.objectStore("notifications").clear();
  await completed(transaction);
  delivered.clear();
  forgetFailures();
  await refresh();
}

/** Retire Startup Notifications Whose Installation Has Left This Backend Session. */
export async function clearPluginNotifications(generation: string, installations: ReadonlySet<string>): Promise<void> {
  const connection = await open();
  const transaction = connection.transaction("notifications", "readwrite");
  const request = transaction.objectStore("notifications").openCursor();
  const removed: string[] = [];
  request.onsuccess = () => {
    const cursor = request.result;
    if (!cursor) return;
    const record = cursor.value as NotificationRecord;
    if (record.pluginSettings && record.id.startsWith(`${generation}:`) && !installations.has(record.pluginSettings)) {
      cursor.delete();
      removed.push(record.id);
    }
    cursor.continue();
  };
  await completed(transaction);
  for (const id of removed) {
    sonner.toast.dismiss(id);
    delivered.delete(`background:${id}`);
    delivered.delete(`action:${id}`);
    if (selectedNotification?.id === id) openNotificationDetails(null);
  }
  if (removed.length) await refresh();
}

export function getNotificationSummary(): Summary {
  return summary;
}

/* === Private Functions === */

function open(): Promise<IDBDatabase> {
  if (database) return database;
  const pending = new Promise<IDBDatabase>((resolve, reject) => {
    let blocked = false;
    const request = indexedDB.open("dokime-notifications", 1);
    request.onupgradeneeded = () => {
      const store = request.result.createObjectStore("notifications", { keyPath: "id" });
      store.createIndex("order", ["at", "id"]);
      store.createIndex("unread", "unread");
    };
    request.onsuccess = () => {
      const connection = request.result;
      if (blocked) {
        connection.close();
        return;
      }
      connection.onclose = () => {
        database = undefined;
      };
      connection.onversionchange = () => {
        connection.close();
        database = undefined;
      };
      resolve(connection);
    };
    request.onerror = () => reject(request.error);
    request.onblocked = () => {
      blocked = true;
      reject(new Error("Another window is keeping notification history open."));
    };
  }).catch((error: unknown) => {
    database = undefined;
    throw error;
  });
  database = pending;
  return pending;
}

function completed(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve();
    transaction.onabort = () => reject(transaction.error ?? new Error("Notification history transaction was aborted."));
    transaction.onerror = () => reject(transaction.error ?? new Error("Notification history transaction failed."));
  });
}

function result<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

function historyFailure(error: unknown, context: FailureContext = "view"): void {
  const failure = failureOf(error, "Notification History Unavailable");
  const destinations = routeFailure(failure, context);
  if (destinations.toast && !delivered.has(failure.id)) {
    remember(delivered.add(failure.id));
    showNotification({
      id: failure.id,
      at: Date.now(),
      title: failure.title,
      description: failure.message,
      source: "Notifications",
      tone: "error",
      unread: 1,
      failure,
    });
  }
  summary = { ...summary, revision: summary.revision + 1, error: failure };
  for (const listener of listeners) listener();
}

async function refresh(): Promise<void> {
  dirty = true;
  if (refreshing) return refreshing;
  refreshing = (async () => {
    while (dirty) {
      dirty = false;
      const connection = await open();
      const transaction = connection.transaction("notifications", "readonly");
      const store = transaction.objectStore("notifications");
      const [count, unread] = await Promise.all([result(store.count()), result(store.index("unread").count(1)), completed(transaction)]);
      summary = { count, unread, revision: summary.revision + 1 };
      for (const listener of listeners) listener();
    }
  })().finally(() => {
    refreshing = undefined;
  });
  return refreshing;
}

export function subscribeNotificationSummary(listener: () => void): () => void {
  listeners.add(listener);
  void refresh().catch(historyFailure);
  return () => {
    listeners.delete(listener);
  };
}

function publish(tone: NotificationTone, title: string, options: NotificationOptions = {}): string | number {
  const { source, pluginSettings, missingSecret, consequences, failure, context = "action", ...display } = options;
  if (failure) {
    const destinations = routeFailure(failure, context);
    if (!destinations.history) return failure.id;
    if (delivered.has(`${context}:${failure.id}`)) return failure.id;
    remember(delivered.add(`${context}:${failure.id}`));
  }
  const origin = source?.trim() || (typeof location === "undefined" ? "" : location.pathname.trim());
  const identity = Array.from(crypto.getRandomValues(new Uint32Array(4)), (value) => value.toString(16)).join("-");
  const record: NotificationRecord = {
    id: failure?.id ?? identity,
    at: Date.now(),
    title: failure?.title ?? title,
    tone,
    unread: 1,
    source: origin && origin !== "/" ? origin : "Desktop",
    description: failure?.message ?? options.description ?? undefined,
    pluginSettings,
    missingSecret,
    consequences,
    failure,
  };
  const id = context === "action" ? showNotification(record, display) : record.id;
  void recordNotification(record).catch((error: unknown) => historyFailure(error, "background"));
  return id;
}

function showNotification(
  record: NotificationRecord,
  options: Omit<ExternalToast<typeof NotificationToast>, "component" | "componentProps" | "description"> = {},
): string | number {
  return sonner.toast[record.tone](NotificationToast, {
    ...options,
    id: options.id ?? record.id,
    componentProps: { record, openDetails: () => openNotificationDetails(record) },
    ...(record.tone === "error" ? { duration: Infinity } : {}),
  });
}

export function subscribeNotificationDetails(listener: () => void): () => void {
  detailsListeners.add(listener);
  return () => {
    detailsListeners.delete(listener);
  };
}

/* === Entry Point === */
