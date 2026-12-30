---
title: C++
description: Set up the Dokime SDK for C++20, and what is particular to it.
---

The C++20 SDK writes test plugins and drives a running host.

## Start a Project

```sh
dokime plugin new my-project --lang cpp
cd my-project
mise trust
dokime plugin dev .
```

This creates a working project and opens it in the app. It downloads the prebuilt SDK of the
matching [release](https://github.com/stokker-technologies/dokime/releases) and checks it, so you need no package manager.

## A Complete Test

Hold a load, sample the output and check that it stays in regulation, at three currents:

```cpp title="src/plugin/suites/power.hpp"
#pragma once
#include <chrono>
#include <string>

#include <dokime/documents.hpp>
#include <dokime/plugin.hpp>

using namespace dokime::templates;
using namespace dokime::documents;

struct Rail : Stream<Rail> {
  double voltage = 0;
  static Row definition() {
    return {.label = "Rail", .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"})}};
  }
};

class RailObserver {
public:
  Rail sample(dokime::operations::Context &) {
    return {.voltage = 12.0};
  }
};

struct LoadParameters {
  double load = 10.0;
  static std::vector<Parameter> definition() {
    return {Parameter::of<&LoadParameters::load>("Load", {.unit = "A", .sweep = {10.0, 20.0, 40.0}})};
  }
};

class LoadTest : public TestTemplate {
public:
  LoadParameters parameters;

  void hold(Context &ctx) {
    ctx.note("Holding " + std::to_string(parameters.load) + " A");
    ctx.sleep(std::chrono::seconds(5));
  }

  Check regulated(Context &ctx) {
    const auto voltage = ctx.statistics(Rail::field(&Rail::voltage));
    return {.label = "Lowest Voltage", .value = voltage.min, .min = 11.88, .unit = "V"};
  }

  static Template definition() {
    const TimeSeries rail{.label = "Rail", .y = {Rail::field(&Rail::voltage)}};
    const Section output{.label = "Output", .cards = {rail}};
    const Document report{.label = "Load Test", .sections = {output}};
    return Template::from<LoadTest>({}, {.execution_document = report,
                                         .steps = {Step::method<&LoadTest::hold>("Hold")},
                                         .criteria = {Criterion::method<&LoadTest::regulated>("Output in Regulation")},
                                         .observers = {Observer::from<RailObserver>({.interval = std::chrono::milliseconds(50)})}});
  }
};

class PowerSuite : public dokime::Suite {
public:
  static dokime::Suite definition() {
    return dokime::Suite::from<PowerSuite>({}, {.identifier = "my_project.power", .templates = {LoadTest::definition()}});
  }
};
```

List the suite in the plugin with `.suites = {PowerSuite::definition()}`.

## Good to Know

**Handlers are ordinary functions.** They may block, because each runs on a thread of its own. Protect data that several of them use.

**Wait with `ctx.sleep`.** It follows the test's clock, so Pause and Stop work. `std::this_thread::sleep_for` doesn't know about
either.

**One object per run.** Dokime creates your test class for each run and calls every step on the same object. Keep what later steps
need in its members.

**Order matters in initializers.** C++ wants designated initializers in the order the struct declares them. The
[reference](../../reference/cpp.md) lists the fields in that order.

## Toolchain

The prebuilt SDK is one archive per system, `dokime-cpp-<version>-<target>` (`.zip` on Windows, `.tar.gz` on Linux), with
headers, static libraries and CMake packages. To use it without the starter, set the unpacked folder in `CMAKE_PREFIX_PATH`.

- **CMake** 4.2 or newer.
- **Linux**: the GCC major version recorded in `dokime-cpp.json`, the C++11 libstdc++ ABI, and glibc no older than the
  recorded version.
- **Windows**: the MSVC toolset recorded there, with `CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL` set before `project()`.

Any other combination needs a build of the SDK from source.

## Read On

- [Write Tests](../tests/parameters.md): one guide per task. Choose your language once, and every example follows.
- [Set Up a Plugin Project](../plugins/project.md): what the files are for.
- [C++ Reference](../../reference/cpp.md): every name, sorted by purpose.
- Example: the [starter](../../../sdk/cpp/examples/starter).
