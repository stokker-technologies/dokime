---
title: Dokime
description: Write a hardware test in code, watch it live and hand over the evidence as one HTML file.
---

Dokime runs hardware tests. You write a test in Python, Rust, C# or C++. An operator watches it live. The finished run becomes a
report that anyone can open in a browser.

![A cycle of three thermal soaks running live: two passed, the third crossing its temperature limit](screenshots/hero-light.png)

Use it when a test drives instruments, runs for longer than you want to watch, and somebody will ask for the evidence later. It
replaces the script that plots into a window and the spreadsheet that goes with it.

## Where to Start

| You want to | Go to |
| --- | --- |
| Try it in a few minutes, without hardware | [Installation](getting-started/installation.md), then [Quickstart](getting-started/quickstart.md) |
| Learn to write tests | [Write Your First Test](tutorials/first-test.md) |
| Run tests that someone else wrote | [Run a Test](guides/app/run-tests.md) |
| Understand the idea first | [How Dokime Works](explanation/how-dokime-works.md) |

## How These Pages Are Organized

- **Tutorials** teach. You follow along and end up with something that works. Begin here if you are new.
- **Guides** help you do one thing, such as asking the operator a question or running tests in CI. They assume you know the basics.
- **Reference** lists every command, option and name. Look things up here.
- **Explanation** tells you why Dokime works as it does. Read it away from the bench.

Code in the guides comes in all four languages. Choose yours once, and every page remembers it.

## Before You Rely on It

Dokime is an alpha, and it's open source under Apache-2.0. A release can still change its interfaces and the way it stores data.
[Back Up and Upgrade](guides/hosts/backup-and-upgrade.md) shows how to keep your results.
