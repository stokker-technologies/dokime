# Dokime Compliance

What an IT department needs to review this release.

| File | What It Is |
| --- | --- |
| `licenses/LICENSE` | The license of Dokime, Apache-2.0. |
| `licenses/NOTICE` | The attribution and trademark notice of Dokime. |
| `licenses/THIRD-PARTY-NOTICES` | The licenses of the libraries that Dokime uses. |
| `components/` | One component list per download, in CycloneDX format, named after the download. |
| `security/audit.json` | Known vulnerabilities in the Rust libraries, as `cargo audit` reported them when the release was built. |
| `security/exceptions.toml` | The accepted findings, each with a reason, an owner and an end date. |
| `security/SECURITY.md` | How to report a vulnerability, and which versions receive fixes. |
| `tests/summary.json` | How many tests ran, passed, failed and were skipped, per system and suite, and the coverage and benchmarks. |

A component list holds what a scan finds in the download, together with every Rust library that Dokime is built from. It can
therefore name a library that the download doesn't contain.

## Left Out

- `Cargo.lock` names some libraries that only the packaging tool brings in. Their findings are in the audit, and their
  exceptions say why they don't affect the product.
- The C++ libraries inside the C++ SDK are listed with their versions in the SDK's own `dokime-cpp.json`, because no public
  audit covers them.
- Raw coverage and profiler output stays with the build. It is large and answers no review question.
- The checksums, their signature and GitHub's build attestations are outside this archive, because they also cover it.
