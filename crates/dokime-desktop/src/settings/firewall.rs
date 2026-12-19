// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

#[derive(serde::Deserialize)]
pub(super) struct FirewallStatus {
    pub required: bool,
    pub message: Option<String>,
}
pub(super) async fn run(action: &'static str, port: u16, bind_address: String) -> Result<FirewallStatus, String> {
    #[cfg(not(windows))]
    {
        let _ = (action, port, bind_address);
        Ok(FirewallStatus { required: false, message: None })
    }
    #[cfg(windows)]
    {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        let identifier = crate::paths::distribution_identity(&program, crate::paths::DEFAULT_APPLICATION_ID)
            .map_err(|error| error.to_string())?
            .identifier;
        let label = "Dokime";
        let literal = |value: &str| format!("'{}'", value.replace('\'', "''"));
        let script = format!(
            "$Action={}; $Program={}; $BundleId={}; $Label={}; $BindAddress={}; $Port={port}\n{}",
            literal(action),
            literal(&program.to_string_lossy()),
            literal(&identifier),
            literal(label),
            literal(&bind_address),
            include_str!("firewall.ps1")
        );
        let encoded = STANDARD.encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let output = tokio::task::spawn_blocking(move || {
            let executable = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .ok_or("Windows system directory is unavailable")?
                .join("System32/WindowsPowerShell/v1.0/powershell.exe");
            dokime_runtime::process::command(executable)
                .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
                .output()
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())??;
        if !output.status.success() {
            if action == "Check" {
                return Ok(FirewallStatus {
                    required: true,
                    message: Some(
                        "Windows Firewall access could not be confirmed. Ask an administrator to check the listener's network policy."
                            .into(),
                    ),
                });
            }
            if action == "Remove" {
                return Ok(FirewallStatus {
                    required: false,
                    message: Some(
                        "Remote access is disabled. Firewall cleanup could not complete; ask an administrator to remove the app's rule."
                            .into(),
                    ),
                });
            }
            return Err("Windows Firewall could not be updated or inspected. Administrator approval may have been cancelled or policy may prevent changes.".into());
        }
        let result = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(result.trim()).map_err(|_| "Windows Firewall returned an unexpected result.".into())
    }
}
