// Dokime — SPDX-License-Identifier: Apache-2.0
import type { ApplicationSettings } from "@generated/typescript/application-settings";

export type PreferencesSection = "appearance";
type PreferenceGroup = keyof ApplicationSettings;
export type PreferenceField = {
  group: PreferenceGroup;
  key: string;
  label: string;
  help: string;
  advanced?: boolean;
  unit?: string;
  max?: number;
  options?: string[];
  kind?: "boolean" | "list";
};

export const PREFERENCE_FIELDS: PreferenceField[] = [
  {
    group: "appearance",
    key: "theme_mode",
    label: "Theme Mode",
    help: "Choose the desktop color mode.",
    options: ["system", "light", "dark"],
  },
  {
    group: "appearance",
    key: "density",
    label: "Density",
    help: "Set the space around desktop controls.",
    options: ["comfortable", "compact", "touch"],
  },
  {
    group: "report",
    key: "plot_points",
    label: "Report Points",
    help: "Maximum points in newly generated plots.",
    unit: "points",
    max: 100000,
  },
  {
    group: "report",
    key: "plot_downsample",
    label: "Report Downsampling",
    help: "Reduction method for newly generated plots.",
    options: ["auto", "raw", "min_max", "lttb"],
  },
  {
    group: "client",
    key: "connect_timeout_ms",
    label: "Connect Timeout",
    help: "Time allowed to establish a new connection.",
    unit: "ms",
    advanced: true,
  },
  {
    group: "client",
    key: "request_timeout_ms",
    label: "Request Timeout",
    help: "Time allowed for a new request.",
    unit: "ms",
    advanced: true,
  },
  {
    group: "telemetry",
    key: "interval_ms",
    label: "Telemetry Interval",
    help: "Delay between telemetry samples.",
    unit: "ms",
    advanced: true,
  },
];
