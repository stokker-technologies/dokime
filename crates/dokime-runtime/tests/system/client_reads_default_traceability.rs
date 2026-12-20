/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client Reads Application and Plugin Traceability From One Execution

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, error::Error};

// Third Party Imports
use tonic::transport::Endpoint;

// Local Imports
use super::support;
use dokime::{EvidenceScope, Termination, Value, value};
use dokime_client_internal::{Client, EvidenceTraceabilityGetOptions};
use dokime_runtime::services;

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
fn client_reads_default_traceability() -> Result<(), Box<dyn Error>> {
    support::run(Box::pin(async {
        let root = support::tempdir()?;
        let server = services::serve("127.0.0.1:0".parse()?, root.path(), support::settings(), support::service_settings()).await?;
        let host = server.host();
        let plugin = host.add_managed("boundary", &support::boundary_fixture()?, &[]).await?;
        let parameters = HashMap::from([(
            "rows".into(),
            Value {
                kind: Some(value::Kind::UnsignedInteger(1)),
            },
        )]);
        let origin = host.materialize(&plugin, "execution.execution.boundary", parameters).await?;
        let cycle = host.start_cycle(vec![origin], "  Ada  ").await?.wait().await?;
        let execution = &cycle.executions[0].execution;
        assert_eq!(Termination::try_from(execution.termination)?, Termination::Completed);

        let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
        let client = Client::from_channel(channel, support::client_settings())?;
        let scope = EvidenceScope {
            execution_id: Some(execution.identifier.clone()),
            ..Default::default()
        };
        let response =
            client.evidence.traceability.get_with(EvidenceTraceabilityGetOptions { scope: Some(scope), ..Default::default() }).await?;
        let entries = response
            .snapshots
            .iter()
            .flat_map(|row| &row.entries)
            .map(|entry| (entry.metadata.as_ref().unwrap().identifier.as_str(), entry))
            .collect::<HashMap<_, _>>();
        let application = &entries["dokime.version"].section;
        assert!(!application.is_empty());
        assert_eq!(&entries["dokime.operator"].section, application);
        assert_eq!(&entries["dokime.machine"].section, application);
        assert_eq!(execution.operator, "Ada");
        assert_eq!(execution.machine, sysinfo::System::host_name()?);
        for (key, expected) in [("dokime.operator", &execution.operator), ("dokime.machine", &execution.machine)] {
            assert_eq!(entries[key].value.as_ref().unwrap().kind, Some(value::Kind::Text(expected.clone())));
        }
        let instrument = entries["execution.model"];
        assert_eq!(instrument.section, "Instrument");
        assert_eq!(instrument.source, "execution");
        server.close().await?;
        Ok(())
    }))
}
