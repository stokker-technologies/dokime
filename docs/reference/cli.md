---
title: Command Line
description: Every dokime command, with its arguments and options.
---

`dokime` runs hosts, builds plugins and drives tests. `dokime <command> --help` prints the same information.

## Global Options

These options work with every command that reaches a host:

| Option | |
| --- | --- |
| `--endpoint <ENDPOINT>` | Address of the host, such as `http://127.0.0.1:7000`. With `dokime server`, the `HOST:PORT` to listen on |
| `--remote <REMOTE>` | An [access file](../guides/hosts/remote-access.md) (`.pair`) for an encrypted connection |
| `--config <CONFIG>` | A [host configuration](configuration.md#host-configuration) file in TOML |
| `--connect-timeout <seconds>` | How long to try to connect |
| `--credential-namespace <NAME>` | Where credentials are kept: a name in the system's credential store, or `file:<absolute folder>` |

Set `DOKIME_REMOTE` to the path of an access file to leave out `--remote`. To reach a host by its address, pass `--endpoint`.
`dokime --version` prints the version, and `--version --json` the full build identity.

## `server`

Run a Dokime Host.

```sh
dokime server [OPTIONS]
```

| | |
| --- | --- |
| `--storage <STORAGE>` | Storage Root; Defaults to the Configured Root |
| `--throwaway` | Serve an Empty Host on a Free Port From a Temporary Root, Deleted When It Stops |
| `--controlled-clock` | Use the Controlled Execution Clock for Deterministic Stories |
| `--env-file <ENV_FILE>` | Read Host Variables From This File; Process Variables Take Precedence |
| `--stop-on-input-end` | Stop Once Standard Input Ends, So the Host Never Outlives the Program That Started It |

## `plugin`

Bundle, Install and Manage Plugins.

### `plugin new`

Create a Plugin Project From an SDK Starter.

```sh
dokime plugin new [OPTIONS] [PATH]
```

| | |
| --- | --- |
| `[PATH]` | Project Folder, New or Without Starter Files; Its Name Becomes the Project Name [default: .] |
| `--lang <LANG>` | SDK Language [default: python] [possible values: rust, python, csharp, cpp] |
| `--from <FROM>` | Use Starter Sources and the Local SDK From This Checkout (DOKIME_NEW_FROM) |
| `--sdk-url <SDK_URL>` | C++ Installed SDK Archive URL or Local Path |
| `--sdk-sha256 <SDK_SHA256>` | C++ SDK Source Archive SHA-256 |

### `plugin dev`

Run a Plugin Against a Disposable Development Host.

```sh
dokime plugin dev [OPTIONS] [PLUGIN]
```

| | |
| --- | --- |
| `[PLUGIN]` | Bundle File or Plugin Folder Containing dokime.toml [default: .] |
| `--no-desktop` | Start the Host and Plugin Without Looking for a Desktop |

### `plugin check`

Check a Plugin Folder's Declarations Without Installing It.

```sh
dokime plugin check [OPTIONS] [FOLDER]
```

| | |
| --- | --- |
| `[FOLDER]` | Plugin Folder Containing dokime.toml [default: .] |
| `--json` | Print the Findings as JSON |

### `plugin schema`

Print the JSON Schema of dokime.toml.

```sh
dokime plugin schema [OPTIONS]
```

### `plugin remove`

Remove an Installed or Registered Plugin.

```sh
dokime plugin remove [OPTIONS] <ENTRY>
```

| | |
| --- | --- |
| `<ENTRY>` | Plugin Entry Name |
| `--json` | Print the Result as JSON |

### `plugin secrets list`

List Each Declared Secret Identifier and Whether Secret Storage Holds It.

```sh
dokime plugin secrets list [OPTIONS] <NAME>
```

| | |
| --- | --- |
| `<NAME>` | Plugin Entry Name |
| `--json` | Print the Result as JSON |

### `plugin list`

List Installed and Registered Plugins.

```sh
dokime plugin list [OPTIONS]
```

| | |
| --- | --- |
| `--json` | Print the Result as JSON |

### `plugin bundle`

Bundle a Plugin Folder Into a .dokime File.

```sh
dokime plugin bundle [OPTIONS] --out <OUT> <FOLDER>
```

| | |
| --- | --- |
| `<FOLDER>` | Plugin Folder Containing dokime.toml |
| `--out <OUT>` | Bundle File to Write |

### `plugin inspect`

Read a Plugin's Declarations Without Installing It.

```sh
dokime plugin inspect [OPTIONS]
```

| | |
| --- | --- |
| `--bundle <BUNDLE>` | Plugin Bundle File |
| `--url <URL>` | Address of a Running Remote Plugin |
| `--json` | Print the Result as JSON |

### `plugin register`

Register a Remote gRPC Plugin by Address.

```sh
dokime plugin register [OPTIONS] <URL>
```

| | |
| --- | --- |
| `<URL>` | Address of the Running Remote Plugin |
| `--json` | Print the Result as JSON |

### `plugin install`

Install a Managed Plugin Bundle.

```sh
dokime plugin install [OPTIONS] <BUNDLE>
```

| | |
| --- | --- |
| `<BUNDLE>` | Plugin Bundle File |
| `--json` | Print the Result as JSON |

## `proto`

Export the Dokime Protocol Contracts.

### `proto export`

Write the Protocol Contracts and Their Imports to a Folder.

```sh
dokime proto export [OPTIONS] --out <OUT>
```

| | |
| --- | --- |
| `--out <OUT>` | Folder to Write the Contracts To |

## `catalog`

Browse the Suites That Installed Plugins Provide.

### `catalog list`

List Available Suites.

```sh
dokime catalog list [OPTIONS]
```

| | |
| --- | --- |
| `--json` | Print the Result as JSON |

### `catalog show`

Show a Suite and Its Templates.

```sh
dokime catalog show [OPTIONS] <SUITE>
```

| | |
| --- | --- |
| `<SUITE>` | Suite Identifier |
| `--json` | Print the Result as JSON |

## `plan`

Select and Materialize Test Cases.

### `plan materialize`

Materialize Cases From a Template and Parameters.

```sh
dokime plan materialize [OPTIONS] --suite <SUITE> --template <TEMPLATE> --out <OUT>
```

| | |
| --- | --- |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--suite <SUITE>` | Suite Identifier |
| `--template <TEMPLATE>` | Template Identifier |
| `--parameters <PARAMETERS>` | JSON File Holding an Object That Maps Parameters to Arrays of Dokime Values |
| `--out <OUT>` | Write the Registered Cases File for cycle create |
| `--json` | Print the Result as JSON |

### `plan preview`

Validate a Case Selection Without Registering It.

```sh
dokime plan preview [OPTIONS] --input-file <INPUT_FILE>
```

| | |
| --- | --- |
| `--input-file <INPUT_FILE>` | Canonical Protobuf JSON Request |
| `--out <OUT>` | Save the Protobuf Reply for Cycle Creation |
| `--json` | Print the Result as JSON |

### `plan register`

Register a Case Selection for Cycle Creation.

```sh
dokime plan register [OPTIONS] --input-file <INPUT_FILE>
```

| | |
| --- | --- |
| `--input-file <INPUT_FILE>` | Canonical Protobuf JSON Request |
| `--out <OUT>` | Save the Protobuf Reply for Cycle Creation |
| `--json` | Print the Result as JSON |

## `cycle`

Create, Run and Seal Test Cycles.

### `cycle list`

List Cycles, Newest First.

```sh
dokime cycle list [OPTIONS]
```

| | |
| --- | --- |
| `--page-size <PAGE_SIZE>` | Cycles per Host Page |
| `--json` | Print the Result as JSON |

### `cycle report`

Download a Cycle's HTML Report.

```sh
dokime cycle report [OPTIONS] --out <OUT> <CYCLE>
```

| | |
| --- | --- |
| `<CYCLE>` | Cycle Identifier |
| `--out <OUT>` | Write the HTML Report to This Path |

### `cycle export`

Download a Self-Contained Evidence ZIP.

```sh
dokime cycle export [OPTIONS] --out <OUT> <CYCLE>
```

| | |
| --- | --- |
| `<CYCLE>` | Cycle Identifier |
| `--out <OUT>` | New ZIP Path; an Existing File Is Refused |

### `cycle create`

Create a Cycle From Registered Cases.

```sh
dokime cycle create [OPTIONS] --cases <CASES>
```

| | |
| --- | --- |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--operator <OPERATOR>` | Operator Name Recorded on the Execution [default: ""] |
| `--cases <CASES>` | Registered Cases File Written by plan register |
| `--label <LABEL>` | Cycle Label [default: Cycle] |
| `--json` | Print the Result as JSON |
| `--id-file <ID_FILE>` | Also Write Each Confirmed UUID on Its Own Line to This File, Created or Truncated Before Connecting |

### `cycle append`

Append Executions to a Cycle.

```sh
dokime cycle append [OPTIONS] --request <REQUEST>
```

| | |
| --- | --- |
| `--request <REQUEST>` | Encoded ExecutionsCreateRequest |
| `--json` | Print the Result as JSON |
| `--id-file <ID_FILE>` | Also Write Each Confirmed UUID on Its Own Line to This File, Created or Truncated Before Connecting |

### `cycle seal`

Seal a Cycle and Freeze Its Evidence.

```sh
dokime cycle seal [OPTIONS] <CYCLE>
```

| | |
| --- | --- |
| `<CYCLE>` | Cycle Identifier |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--json` | Print the Result as JSON |

### `cycle rerun`

Create a New Cycle That Reruns a Cycle's Cases.

```sh
dokime cycle rerun [OPTIONS] <CYCLE>
```

| | |
| --- | --- |
| `<CYCLE>` | Cycle to Rerun |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--operator <OPERATOR>` | Operator Name Recorded on the Execution [default: ""] |
| `--json` | Print the Result as JSON |
| `--id-file <ID_FILE>` | Also Write Each Confirmed UUID on Its Own Line to This File, Created or Truncated Before Connecting |

## `execution`

Run, Watch and Report Executions.

### `execution show`

Show an Execution.

```sh
dokime execution show [OPTIONS] <EXECUTION>...
```

| | |
| --- | --- |
| `<EXECUTION>...` | Execution Identifiers |
| `--schemas` | Fetch Frozen Descriptors Once per Digest |
| `--json` | Print the Result as JSON |

### `execution list`

List Executions.

```sh
dokime execution list [OPTIONS]
```

| | |
| --- | --- |
| `--page-size <PAGE_SIZE>` | Executions per Host Page |
| `--cycle <CYCLE>` | List Only This Cycle's Executions |
| `--json` | Print the Result as JSON |

### `execution start`

Start an Execution.

```sh
dokime execution start [OPTIONS] <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--operator <OPERATOR>` | Operator Name Recorded on the Execution [default: ""] |
| `--json` | Print the Result as JSON |

### `execution stop`

Stop a Running Execution.

```sh
dokime execution stop [OPTIONS] <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--json` | Print the Result as JSON |

### `execution wait`

Follow an Execution's Progress Until It Ends.

```sh
dokime execution wait [OPTIONS] <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--json` | Print the Result as JSON |

### `execution report`

Download an Execution's HTML Report.

```sh
dokime execution report [OPTIONS] --out <OUT> <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--out <OUT>` | Write the HTML Report to This Path |

### `execution export`

Download a Self-Contained Evidence ZIP.

```sh
dokime execution export [OPTIONS] --out <OUT> <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--out <OUT>` | New ZIP Path; an Existing File Is Refused |

### `execution prompt next`

Wait for an Execution's Next Prompt.

```sh
dokime execution prompt next [OPTIONS] <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--json` | Print the Result as JSON |
| `--id-file <ID_FILE>` | Also Write Each Confirmed UUID on Its Own Line to This File, Created or Truncated Before Connecting |

### `execution prompt answer`

Answer a Pending Prompt.

```sh
dokime execution prompt answer [OPTIONS] <EXECUTION>
```

| | |
| --- | --- |
| `<EXECUTION>` | Execution Identifier |
| `--request-id <REQUEST_ID>` | Reuse This Identity When Retrying the Same Mutation |
| `--prompt <PROMPT>` | Prompt Identifier; Defaults to the Execution's Pending Prompt |
| `--choice <CHOICE>` | Label of the Chosen Answer When the Prompt Offers Choices |
| `--value <NAME=VALUE>` | Answer One Field; the Others Keep the Value the Form Opened With |
| `--cancel` | Cancel the Prompt, Which Fails the Step Unless It Handles That |
| `--json` | Print the Result as JSON |

### `execution prompt show`

Show a Prompt.

```sh
dokime execution prompt show [OPTIONS] <PROMPT>
```

| | |
| --- | --- |
| `<PROMPT>` | Prompt Identifier |
| `--json` | Print the Result as JSON |

## `doctor`

Diagnose Local Host Problems.

### `doctor storage`

Check That a Storage Root Opens and Is Writable.

```sh
dokime doctor storage [OPTIONS]
```

| | |
| --- | --- |
| `--storage <STORAGE>` | Storage Root to Check; Defaults to the Configured Root |
| `--json` | Print the Result as JSON |

## `access`

Grant Operators and Clients Access to a Host.

### `access pairing export`

Export a .pair File for an Operator or Client.

```sh
dokime access pairing export [OPTIONS] --label <LABEL>
```

| | |
| --- | --- |
| `--out <OUT>` | Pairing File to Write [default: operator.pair] |
| `--label <LABEL>` | Name Shown for This Pairing on the Host |
| `--json` | Print the Result as JSON |

### `access listen`

Accept Paired Clients From the Network; a New Address or Name Revokes Existing Pairings.

```sh
dokime access listen [OPTIONS] <ADDRESS>
```

| | |
| --- | --- |
| `<ADDRESS>` | This Host's Network Address and Port, Such as 192.168.1.20:7443 |
| `--name <HOST>` | Another Name or Address Clients Reach This Host By; Repeat for Each |

## `status`

Show Host Status.

```sh
dokime status [OPTIONS]
```

| | |
| --- | --- |
| `--json` | Print the Result as JSON |

## `operation`

Discover and Call Host Operations.

### `operation call`

Call an Operation With a JSON Request.

```sh
dokime operation call [OPTIONS] <OPERATION>
```

| | |
| --- | --- |
| `<OPERATION>` | Operation Identifier |
| `--json <JSON>` | Typed Request as Protobuf JSON |
| `--input-file <INPUT_FILE>` | Read the Typed Request From This Protobuf JSON File |

### `operation show`

Show an Operation's Declaration.

```sh
dokime operation show [OPTIONS] <OPERATION>
```

| | |
| --- | --- |
| `<OPERATION>` | Operation Identifier |
| `--json` | Print the Result as JSON |

### `operation list`

List the Operations Clients Can Call.

```sh
dokime operation list [OPTIONS]
```

| | |
| --- | --- |
| `--json` | Print the Result as JSON |

## `completions`

Print a Shell Completion Script.

```sh
dokime completions [OPTIONS] <SHELL>
```

| | |
| --- | --- |
| `<SHELL>` | Shell to Complete In [possible values: bash, elvish, fish, powershell, zsh] |

## `installer`

Assemble Native Dokime Installers.

### `installer package`

Package an Installer From a Manifest.

```sh
dokime installer package [OPTIONS]
```

| | |
| --- | --- |
| `--manifest <MANIFEST>` | Installer Manifest [default: installer.toml] |
| `--artifacts <ARTIFACTS>` | Use This Local Distribution Folder Instead of Downloading the Release |
| `--plugin <PATH>` | Include an External Plugin Bundle or Plugin Archive; Repeat for Each Path |
| `--output <OUTPUT>` | Output Folder [default: dist] |
| `--sign` | Sign With the Manifest's Signing Configuration |
| `--format <FORMATS>` | Installer Formats to Build; Defaults to the Target's Formats [possible values: nsis, deb, rpm] |
| `--target <TARGET>` | Target Triple Overriding the Manifest |
| `--json` | Print the Result as JSON |
