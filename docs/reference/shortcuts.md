# Keyboard Shortcuts

Press `Ctrl` `/` in the app to see them.

| Keys | |
| --- | --- |
| `Ctrl` `Shift` `P` | Commands |
| `Ctrl` `K` or `Ctrl` `P` | Search |
| `Ctrl` `1`, `2`, `3` | Cycles, Library, Notifications |
| `Alt` `←`, `Alt` `→` | Back, forward |
| `Ctrl` `B` | Show or hide the sidebar |
| `` Ctrl ` `` | Show or hide the console |
| `F11` | Focus mode |
| `Ctrl` `+`, `-`, `0` | Larger, smaller, normal text |
| `Ctrl` `,` | Settings |
| `Ctrl` `Q` | Quit |

## Change Them

Write your own in `user.toml`, in the `keybindings` folder of the [app's data folder](configuration.md#folders). `default.toml`
beside it lists every command and is rewritten at each start.

```toml title="user.toml"
[Global]
"secondary-j" = "ToggleConsole"
"f11" = ""
```

`secondary` is `Ctrl`, or `Cmd` on a Mac. An empty command turns a shortcut off. Restart Dokime to apply the file.
