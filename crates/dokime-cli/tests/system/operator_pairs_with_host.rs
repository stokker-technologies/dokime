/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Export Remote Access and Reconnect to the Same Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::fs;

// Third Party Imports
use serde_json::Value;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[test]
fn operator_pairs_with_host() -> Result<(), Box<dyn Error>> {
    super::credentials::run(Box::pin(async {
        tokio::time::timeout(super::HANG_GUARD, async {
            // Export Access, Enabling the Host's Saved Listener Automatically
            let host = super::HostProcess::start().await?;
            let path = host._root.path().join("operator.pair");
            let output = super::command()
                .current_dir(host._root.path())
                .args(["--endpoint", &host.endpoint, "access", "pairing", "export", "--label", "Operator", "--json"])
                .output()
                .await?;
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let output = String::from_utf8(output.stdout)?;
            let exported: Value = serde_json::from_str(&output)?;
            let original = fs::read(&path)?;
            let mut pairing: Value = serde_json::from_slice(&original)?;
            let key = pairing["access_key"].as_str().unwrap().to_owned();
            assert!(!output.contains(&key));

            // Refuse Other Suffixes Before Reading or Publishing Pairing Credentials
            let invalid = path.with_extension("json");
            fs::write(&invalid, &original)?;
            let refused = super::command().args(["--remote", invalid.to_str().unwrap(), "status", "--json"]).output().await?;
            assert_eq!(refused.status.code(), Some(2));
            fs::remove_file(&invalid)?;
            let refused = super::command()
                .args([
                    "--endpoint",
                    &host.endpoint,
                    "access",
                    "pairing",
                    "export",
                    "--label",
                    "Invalid",
                    "--out",
                    invalid.to_str().unwrap(),
                ])
                .output()
                .await?;
            assert_eq!(refused.status.code(), Some(2));
            assert!(!invalid.exists());

            // Reconnect With Pinned Trust and Verify Both Library and Product Reads
            let status: Value = serde_json::from_str(&super::run(&["--remote", path.to_str().unwrap(), "status", "--json"]).await?)?;
            assert_eq!(status["status"]["identity"]["host_id"], pairing["backend_identifier"]);
            super::run(&["--remote", path.to_str().unwrap(), "plugin", "list", "--json"]).await?;
            super::run(&["--remote", path.to_str().unwrap(), "catalog", "list", "--json"]).await?;
            super::run(&["--remote", path.to_str().unwrap(), "execution", "list", "--json"]).await?;
            let call: Value = serde_json::from_str(
                &super::run(&["--remote", path.to_str().unwrap(), "operation", "call", "dokime.host.v1.Status/Get", "--json", "{}"])
                    .await?,
            )?;
            assert_eq!(call["status"]["identity"], status["status"]["identity"]);
            let environment = super::command().env("DOKIME_REMOTE", &path).args(["status", "--json"]).output().await?;
            assert!(environment.status.success());
            let address = super::command().env("DOKIME_REMOTE", &host.endpoint).args(["status", "--json"]).output().await?;
            assert!(address.status.success());
            let refused = super::command().env("DOKIME_REMOTE", "lab.json").args(["status", "--json"]).output().await?;
            assert_eq!(refused.status.code(), Some(2));

            // Continue Past an Endpoint With Different TLS Trust
            let other = super::HostProcess::start().await?;
            let other_path = other._root.path().join("other.pair");
            super::run(&[
                "--endpoint",
                &other.endpoint,
                "access",
                "pairing",
                "export",
                "--label",
                "Other",
                "--out",
                other_path.to_str().unwrap(),
            ])
            .await?;
            let other_pairing: Value = serde_json::from_slice(&fs::read(&other_path)?)?;
            pairing["endpoints"].as_array_mut().unwrap().insert(0, other_pairing["endpoints"][0].clone());
            fs::write(&path, serde_json::to_vec(&pairing)?)?;
            let fallback: Value = serde_json::from_str(&super::run(&["--remote", path.to_str().unwrap(), "status", "--json"]).await?)?;
            assert_eq!(fallback["status"]["identity"], status["status"]["identity"]);
            other.close().await?;
            pairing = serde_json::from_slice(&original)?;

            // Refuse the Wrong Backend Without Leaking the Pairing Key
            pairing["backend_identifier"] = "another-backend".into();
            fs::write(&path, serde_json::to_vec(&pairing)?)?;
            let refused = super::command().args(["--remote", path.to_str().unwrap(), "status", "--json"]).output().await?;
            assert_eq!(refused.status.code(), Some(3));
            assert!(!String::from_utf8(refused.stderr)?.contains(&key));
            fs::write(&path, &original)?;

            // Existing Secret Files Are Never Replaced by Another Export
            let refused = super::command()
                .args([
                    "--endpoint",
                    &host.endpoint,
                    "access",
                    "pairing",
                    "export",
                    "--label",
                    "Replacement",
                    "--out",
                    path.to_str().unwrap(),
                ])
                .output()
                .await?;
            assert_eq!(refused.status.code(), Some(2));
            assert_eq!(fs::read(&path)?, original);

            // Revoke This Pairing Through Access and Observe Its Next Connection Fail
            let request = serde_json::json!({"name": exported["pairing_id"]}).to_string();
            super::run(&["--endpoint", &host.endpoint, "operation", "call", "dokime.host.v1.access.Pairings/Delete", "--json", &request])
                .await?;
            let refused = super::command().args(["--remote", path.to_str().unwrap(), "status", "--json"]).output().await?;
            assert_eq!(refused.status.code(), Some(3));
            assert!(!String::from_utf8(refused.stderr)?.contains(&key));

            // Remove Every Protected Credential Through the Host Removal Operation
            host.close().await?;
            Ok(())
        })
        .await?
    }))
}
