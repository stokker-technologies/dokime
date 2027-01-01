# Usage Statistics

Dokime can share how often it is used, if you agree. This page lists every value it sends, and how to stop it or delete what
was sent.

Nothing is collected until you choose **Share Statistics**. Dokime asks once, from its second start on. Any other way out of
the question is a No, and Dokime works the same either way. A version without a server address never asks and never sends.

## What Is Sent

One entry for each day you use Dokime:

| Value | Example |
| --- | --- |
| The app and the version of this list | `dokime`, `1` |
| A random number for this installation | `3f9c…` |
| The day, in UTC | `2027-01-31` |
| Dokime's version | `0.1.30` |
| Active time, as one of five ranges | `30m_to_2h` |
| How many test runs completed | `4` |

- **Active time** is time with keyboard or mouse input in Dokime's window. Pauses of more than two minutes are left out. The
  ranges are under 5 minutes, 5 to 30 minutes, 30 minutes to 2 hours, 2 to 4 hours, and over 4 hours.
- **Completed test runs** are runs on this PC that finished by themselves, whatever their result. Stopped runs are not counted.
- **The random number** tells installations apart and lets you delete your entries. It is not made from anything on your PC,
  but it does link one installation's days, so the entries are pseudonymous, not anonymous.

Nothing else is sent: no tests, results, text, files, paths, names, accounts or details of your PC or instruments. The server
refuses an entry with any other field.

## How Long It Lasts

Collection ends by itself on 31 March 2027, also in a version you never update. Entries that were still waiting are dropped,
and the server refuses any that arrive later. It deletes each day's entry after 90 days, so the last one is gone by 30 June
2027. Your network address is not stored, neither with the entries nor in a log.

## Stop or Delete

Under **Settings > Privacy**:

- **Share Usage Statistics** turns sharing off. Sending stops immediately and entries that were waiting are deleted.
- **Delete Usage Data** also deletes everything this installation sent from the server, even after sharing was turned off or
  the collection ended. If you share again later, Dokime uses a new random number.

Dokime keeps the random number and the entries that wait in `usage.json`, in its [data folder](configuration.md#folders).
Without a connection it holds at most the last 31 days. The number stays after you turn sharing off, because deleting your data
needs it, and goes when you use Delete Usage Data.

An organization can turn sharing off for every user with a [policy](../guides/hosts/organizations.md#set-policies). No policy
turns it on.

## Try It with a Server of Your Own

`DOKIME_USAGE_SERVER` names the server Dokime reports to. It must use HTTPS, except for one on the same PC:

```sh
DOKIME_USAGE_SERVER=http://127.0.0.1:8080 dokime-gui
```
