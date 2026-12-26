/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Connect Through and Export Portable Pairing Files

/* === Imports === */

// Standard Library Imports
use std::{
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

// Third Party Imports
use dokime::Pairing;
use tempfile::NamedTempFile;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};

// Local Imports
use crate::Result;
use crate::error::Error;
use crate::settings::Settings;
use dokime_client_internal::{
    AccessListenerGetOptions, AccessListenerSetOptions, AccessPairingsDeleteOptions, CallOptions, Client, StatusGetOptions, create_pairing,
    move_listener, pairing_endpoints,
};

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct ExportArgs {
    #[arg(long, default_value = "operator.pair", help = "Pairing File to Write")]
    out: PathBuf,

    #[arg(long, help = "Name Shown for This Pairing on the Host")]
    label: String,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

#[derive(clap::Args)]
pub(crate) struct ListenArgs {
    #[arg(help = "This Host's Network Address and Port, Such as 192.168.1.20:7443")]
    address: SocketAddr,

    #[arg(long = "name", value_name = "HOST", help = "Another Name or Address Clients Reach This Host By; Repeat for Each")]
    names: Vec<String>,
}

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Manage Pairing Files.
    #[command(subcommand)]
    Pairing(PairingCommand),

    /// Accept Paired Clients From the Network; a New Address or Name Revokes Existing Pairings.
    Listen(ListenArgs),
}

#[derive(clap::Subcommand)]
pub(crate) enum PairingCommand {
    /// Export a .pair File for an Operator or Client.
    Export(ExportArgs),
}

/* === Implementations === */

impl Command {
    pub(crate) fn action(&self) -> &'static str {
        match self {
            Self::Pairing(_) => "Export Access Pairing",
            Self::Listen(_) => "Open Listener",
        }
    }
}

/* === Public Functions === */

/// Reads the `.pair` File Every Remote Command Connects Through; the CLI Pins HTTPS Hosts Only.
pub(crate) fn read(path: &Path) -> Result<Pairing> {
    let pairing = Pairing::read(path).map_err(|error| Error::Invalid(error.to_string()))?;
    if pairing.certificate_pem.is_none() || pairing.access_key.is_none() {
        return Err(Error::Invalid("Connect Pairing: Export a Pairing With Its Pinned Certificate and Access Key".into()));
    }
    Ok(pairing)
}

/// The First Endpoint That Answers as the Paired Host, Else Every Endpoint's Failure in File Order.
pub(crate) async fn channel(pairing: &Pairing, settings: &Settings) -> Result<Channel> {
    let mut failures = Vec::new();
    for endpoint in &pairing.endpoints {
        let result: Result<_> = async {
            let certificate = pairing.certificate_pem.as_deref().unwrap_or_default();
            let tls = ClientTlsConfig::new().ca_certificate(Certificate::from_pem(certificate));
            let channel = Endpoint::from_shared(endpoint.clone())?
                .tls_config(tls)?
                .connect_timeout(Duration::from_secs(settings.connect_timeout_s))
                .connect()
                .await?;
            let client = Client::from_channel(channel.clone(), settings.client())?;
            let reply = client.status.get_with(StatusGetOptions { context: settings.context()? }).await?;
            let identity = reply.status.and_then(|status| status.identity).ok_or("Host Did Not Report Its Identity")?;
            if identity.host_id != pairing.backend_identifier {
                return Err("Pairing Backend Identity Differs; Export a Pairing From the Intended Host".into());
            }
            Ok(channel)
        }
        .await;
        match result {
            Ok(channel) => return Ok(channel),
            Err(error) => failures.push(format!("{endpoint}: {error}")),
        }
    }
    Err(format!("Connect Pairing: {}; Check the Host Listener or Export a New Pairing", failures.join("; ")).into())
}

pub(crate) async fn run(command: Command, endpoint: Option<String>, settings: Settings) -> Result<()> {
    let args = match command {
        Command::Pairing(PairingCommand::Export(args)) => args,
        Command::Listen(args) => return listen(args, endpoint, settings).await,
    };
    if args.out.extension().and_then(|value| value.to_str()) != Some("pair") {
        return Err(Error::Invalid("Export to a .pair File".into()));
    }
    if args.out.exists() {
        return Err(Error::Invalid("Choose a New Pairing Destination; the File Already Exists".into()));
    }
    let parent = args.out.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut output = NamedTempFile::new_in(parent)?;
    let client = settings.sdk(endpoint).await?;
    let (pairing, id) = create_pairing(&client, &settings.context()?, args.label).await?;

    // Publish Secret Bytes Atomically; Revoke the New Pairing if Publication Fails
    let result: Result<()> = (|| {
        let bytes = pairing.to_bytes().map_err(|error| Error::Invalid(error.to_string()))?;
        output.write_all(&bytes)?;
        output.as_file().sync_all()?;
        output.persist_noclobber(&args.out)?;
        Ok(())
    })();
    if let Err(error) = result {
        let context: CallOptions = settings.context()?;
        client.access.pairings.delete_with(id, AccessPairingsDeleteOptions { context }).await?;
        return Err(error);
    }
    if args.json {
        crate::output::line(serde_json::json!({"path": args.out, "pairing_id": id}))?;
    } else {
        crate::output::line(format!("Exported Pairing {id} to {}", args.out.display()))?;
    }
    Ok(())
}

/* === Private Functions === */

async fn listen(args: ListenArgs, endpoint: Option<String>, settings: Settings) -> Result<()> {
    if args.address.ip().is_unspecified() && args.names.is_empty() {
        return Err(Error::Invalid("Supply --name With This Host's Network Name or Address, or Listen on One Address".into()));
    }
    let client = settings.sdk(endpoint).await?;
    let current = client.access.listener.get_with(AccessListenerGetOptions { context: settings.context()? }).await?;
    let mut value = current.value.ok_or("Open Listener: Host Did Not Report Listener Settings")?;
    value.enabled = true;
    move_listener(&mut value, args.address.to_string());
    for name in args.names {
        if !value.certificate_names.contains(&name) {
            value.certificate_names.push(name);
        }
    }
    let names = value.certificate_names.clone();
    let options = AccessListenerSetOptions { context: settings.context()? };
    let bound = client.access.listener.set_with(value, current.revision, options).await?.bound_endpoint;
    for endpoint in pairing_endpoints(&bound, &names).map_err(Error::Invalid)? {
        crate::output::line(endpoint)?;
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use tokio::net::TcpSocket;

    use crate::settings::Settings;
    use dokime::Pairing;

    #[tokio::test]
    async fn all_endpoint_failures_are_reported_in_file_order() -> crate::Result<()> {
        let first = TcpSocket::new_v4()?;
        first.bind("127.0.0.1:0".parse()?)?;
        let second = TcpSocket::new_v4()?;
        second.bind("127.0.0.1:0".parse()?)?;
        let endpoints = vec![format!("https://{}", first.local_addr()?), format!("https://{}", second.local_addr()?)];
        let pairing = Pairing {
            version: Pairing::VERSION,
            endpoints: endpoints.clone(),
            backend_identifier: "intended-host".into(),
            label: "Operator".into(),
            certificate_pem: Some(String::new()),
            access_key: Some("test-key".into()),
        };

        let error = super::channel(&pairing, &Settings::default()).await.unwrap_err();
        let message = error.to_string();
        assert!(message.find(&format!("{}:", endpoints[0])).unwrap() < message.find(&format!("{}:", endpoints[1])).unwrap());
        assert!(!message.contains("test-key"));
        Ok(())
    }
}
