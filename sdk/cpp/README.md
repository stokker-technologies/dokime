# Dokime C++ SDK

**Prove it works, in C++.**
Write hardware tests for [Dokime](https://github.com/stokker-technologies/dokime) and run them on any host, in C++20.

[Install](#install) · [Write a Test](#write-a-test) · [Guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/cpp.md) · [Docs](https://github.com/stokker-technologies/dokime/blob/dev/docs/index.md) · [Releases](https://github.com/stokker-technologies/dokime/releases)

## Install

Start from a project that downloads and verifies the SDK, with the [`dokime` command](https://github.com/stokker-technologies/dokime#install):

```sh
dokime plugin new my-project --lang cpp
cd my-project
mise trust
dokime plugin dev .   # try it on a throwaway host
```

Or unpack the C++ SDK for your system from a [release](https://github.com/stokker-technologies/dokime/releases)
and add its folder to `CMAKE_PREFIX_PATH`. It holds every dependency, so no package manager is needed. CMake 4.2 or later:

```cmake
find_package(Dokime CONFIG REQUIRED)
target_link_libraries(soak PRIVATE Dokime::Client)
```

A library that only declares tests links the smaller `Dokime::Plugin`. `dokime-cpp.json` in the package records what it was
built with:

- On Windows, use the MSVC toolset it names and set `CMAKE_MSVC_RUNTIME_LIBRARY` to `MultiThreadedDLL` before `project()`.
- On Linux, use the compiler major version it names, the C++11 ABI of libstdc++ and a glibc at least as new.

Any other toolchain needs a build of the SDK from source.

## Write a Test

One file declares a stream, a step and a limit, then runs the test on a host.

```cpp
#include <chrono>
#include <iostream>

#include <dokime/client.hpp>
#include <dokime/plugin.hpp>

using namespace dokime::templates;

struct Temperature : Stream<Temperature> {
  double part = 0;
  static Row definition() {
    return {.label = "Temperature", .fields = {Field::of<&Temperature::part>("Part", {.unit = "°C"})}};
  }
};

class Thermocouple {
public:
  Temperature sample(dokime::operations::Context &) {
    return {.part = 84.2}; // read your instrument here
  }
};

class ThermalSoak : public TestTemplate {
public:
  void soak(Context &ctx) {
    ctx.sleep(std::chrono::seconds(5));
  }
  Check below_limit(Context &ctx) {
    const auto part = ctx.statistics<&ThermalSoak::soak>(Temperature::field(&Temperature::part));
    return {.label = "Highest Temperature", .value = part.max, .max = 95.0, .unit = "°C"};
  }
  static Template definition() {
    return Template::from<ThermalSoak>({}, {.steps = {Step::method<&ThermalSoak::soak>("Soak")},
                                            .criteria = {Criterion::method<&ThermalSoak::below_limit>("Stays Below Limit")},
                                            .observers = {Observer::from<Thermocouple>({.interval = std::chrono::milliseconds(100)})}});
  }
};

class Climate : public dokime::Suite {
public:
  static dokime::Suite definition() {
    return dokime::Suite::from<Climate>({}, {.identifier = "bench.climate", .templates = {ThermalSoak::definition()}});
  }
};

class Bench : public dokime::Plugin {
public:
  Bench() : dokime::Plugin(dokime::Plugin::from<Bench>("0.1.0", {.suites = {Climate::definition()}})) {}
};

int main() {
  auto client = dokime::connect(); // DOKIME_REMOTE: a host address or .pair file
  client.plugins().register_plugin(Bench{});
  auto run = client.run<ThermalSoak>();
  std::cout << "Passed: " << (run.outcome().status == dokime::ResultStatus::Passed) << '\n';
  client.close();
}
```

Set `DOKIME_REMOTE` to a running host, such as `http://127.0.0.1:7000`, and run it. The run, its samples and the checked
limit are stored there, and the desktop app shows them live. Without a host, `dokime server --endpoint 127.0.0.1:7000
--storage ./data` starts one.

A suite's identifier starts with its plugin's, as in `bench.climate`. In a test, `dokime::testing::TestHost` from
`Dokime::Testing` starts an empty host and deletes it afterwards.

## Learn More

- [C++ guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/cpp.md): parameters, observers, prompts, files, operations and the client.
- [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/cpp/examples/starter): the project `dokime plugin new` creates.

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#build):

```sh
mise -C sdk/cpp run prepare
mise -C sdk/cpp run format
mise -C sdk/cpp run check -- --preset tests
mise -C sdk/cpp run build -- --preset tests
mise -C sdk/cpp run test -- --preset tests
mise -C sdk/cpp run build -- --preset release --target dokime_testing
mise -C sdk/cpp run package
mise -C sdk/cpp run consumer
```

`package -- --preset release` packs an existing build into `target/cp/release/dokime-cpp-<version>-<target>`, a `.zip` on
Windows and a `.tar.gz` on Linux. `consumer -- --source PATH` builds a project against that package. `build` and `test` take
`--sdk-package PATH`, an SDK archive or its extracted folder, and then compile only the tests and examples against it.

vcpkg builds the native dependencies once, in Release, as static libraries on the dynamic runtime. Debug builds of the SDK
use that runtime too, also on Windows. `test:host` runs the tests that need a host.
