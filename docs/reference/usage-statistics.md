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
- **The random number** tells installations apart and lets you delete your entries. After 90 days without an entry, an
  installation counts as new again. The number is not made from anything on your PC, but it does link one installation's days, so
  the entries are pseudonymous, not anonymous.

Nothing else is sent: no tests, results, text, files, paths, names, accounts or details of your PC or instruments. The server
refuses an entry with any other field.

## How Long It Lasts

Sharing continues until you turn it off. The server deletes each day's entry 90 days after that day, and refuses entries for
days more than 30 days back.

Weekly totals are kept for good, such as how many installations were active in a week, how many came back and how many test runs
they completed. They are formed about ten weeks after the week ends, hold no installation numbers, and leave out any number about
fewer than five installations or that would reveal one.

Your network address reaches the server with each request, as on any website. The server holds it in memory for at most an hour to
limit how many requests one address can make, and never saves it, neither with the entries nor in a log.

## Stop or Delete

Under **Settings > Privacy**:

- **Share Usage Statistics** turns sharing off. Sending stops immediately and entries that were waiting are deleted.
- **Delete Usage Data** turns sharing off and deletes everything this installation sent from the server. It works when sharing is
  already off, too. Your entries then no longer count in weekly totals that are formed later. Totals formed before stay, because
  nothing in them points to your installation. If you share again later, Dokime uses a new random number.

Dokime keeps the random number and the entries that wait in `usage.json`, in its [data folder](configuration.md#folders), next to
two empty files that let several running copies share it.
Without a connection it holds at most the last 31 days. The number stays after you turn sharing off, because deleting your data
needs it, and goes when you use Delete Usage Data. It also stays when you update Dokime, or uninstall it and install it again, so
that one installation is not counted twice.

If the server can't be reached, Delete Usage Data keeps the number, so that you can try again. If you remove the data folder by
hand, the number is gone and nobody can tell which entries were yours. They stay until their 90 days are over, so use Delete
Usage Data first.

An organization can turn sharing off for every user with a [policy](../guides/hosts/organizations.md#set-policies). No policy
turns it on.

## Who Is Responsible

Stokker Technologies receives the entries and uses them only to see whether Dokime is useful and whether people keep using it.
Write to [privacy@stokkertechnologies.ch](mailto:privacy@stokkertechnologies.ch) with questions, or if you want your entries
deleted and can't do it in the app. Include the random number from `usage.json`, because nothing else identifies your entries.

## Try It with a Server of Your Own

`DOKIME_USAGE_SERVER` names the server Dokime reports to. It must use HTTPS, except for one on the same PC:

```sh
DOKIME_USAGE_SERVER=http://127.0.0.1:8080 dokime-gui
```
