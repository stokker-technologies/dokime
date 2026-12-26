/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Fabric Stand-In: Serve OneLake and Microsoft Sign-In Locally Until Stopped

/* === Imports === */

use std::sync::{Arc, Mutex};
use std::{env, io, path::PathBuf};

use plugin_fabric_standin::{Lake, serve};

/* === Entry Point === */

#[tokio::main]
async fn main() -> io::Result<()> {
    let address = env::var("STANDIN_ADDRESS").unwrap_or_else(|_| "0.0.0.0:7443".into());
    let root = PathBuf::from(env::var("STANDIN_ROOT").unwrap_or_else(|_| "standin-data".into()));
    let lake = Arc::new(Mutex::new(Lake::stored(&root)?));
    let listener = tokio::net::TcpListener::bind(&address).await?;
    let port = listener.local_addr()?.port();
    serve(lake, listener)?;
    println!("Fabric stand-in listening on port {port}, keeping files in {}", root.display());
    println!("In Dokime, Settings > Plugins > Microsoft Fabric:");
    println!("  Shared Store      http://localhost:{port}/Testing/Results.Lakehouse/Files/dokime");
    println!("  Power BI Tables   http://localhost:{port}/Testing/Results.MountedRelationalDatabase/Files/LandingZone");
    println!("  Fabric API        http://localhost:{port}");
    println!("  Tenant            contoso.com");
    println!("  App ID            dokime");
    println!("  Sign-In Endpoint  http://localhost:{port}");
    println!("Then press Sign In (any account name works), or save any App Secret for a lab machine.");
    tokio::signal::ctrl_c().await
}
