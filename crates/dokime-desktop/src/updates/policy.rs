// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_packaging::organization::{
    self,
    policy::{Mode, Source, UpdatePolicy},
};
use dokime_runtime::policy::Policy;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub automatic: bool,
    pub feed: Option<String>,
    pub skip: Option<String>,
    pub checked: Option<u64>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic: true,
            feed: None,
            skip: None,
            checked: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct PolicySource {
    pub organization: Option<UpdatePolicy>,
    pub feed: String,
    pub disabled: bool,
    pub automatic: bool,
    pub reason: Option<String>,
}

pub(crate) fn organization() -> Result<Option<UpdatePolicy>, String> {
    let enforced = Policy::read().map_err(|_| "Cannot read organization policy")?;
    let installed =
        std::env::current_exe().ok().and_then(|exe| dokime_packaging::installation::directory(&exe).ok().and_then(organization::installed));
    let mut pack = installed
        .as_deref()
        .map(organization::read)
        .transpose()?
        .and_then(|pack| pack.manifest.get("updates").cloned())
        .map(|value| value.try_into().map_err(|_| "Invalid organization update settings"))
        .transpose()?;
    if enforced.update_manifest.is_some() || enforced.update_mode.is_some() {
        let policy = pack.get_or_insert_with(|| UpdatePolicy { mode: Mode::Manual, ..Default::default() });
        if let Some(manifest) = enforced.update_manifest {
            policy.source = Some("organization".into());
            policy.connections.clear();
            policy.sources = [("organization".to_string(), Source::Direct { manifest, plugins: None })].into();
        }
        if let Some(mode) = enforced.update_mode {
            policy.mode = mode;
        }
    }
    if let Some(policy) = &pack {
        policy.validate()?;
    }
    Ok(pack)
}

impl PolicySource {
    pub fn select(personal: &Preferences, org: Result<Option<UpdatePolicy>, String>) -> Self {
        let off =
            std::env::var("DOKIME_UPDATES").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "no" | "false" | "0"));
        let mut reason = org.as_ref().err().cloned();
        let organization = org.ok().flatten();
        let mut automatic = personal.automatic;
        let mut disabled = reason.is_some() || off;
        let feed = if let Some(policy) = &organization {
            automatic = policy.mode == Mode::AutomaticCheck;
            disabled |= policy.mode == Mode::Disabled;
            reason = Some(if disabled { "Updates disabled by your organization." } else { "Updates managed by your organization." }.into());
            match policy.source.as_ref().and_then(|name| policy.sources.get(name)) {
                Some(Source::Direct { manifest, .. }) => manifest.clone(),
                Some(Source::Github { repository }) => format!("GitHub · {repository}"),
                Some(Source::Gitlab { project, .. }) => format!("GitLab · {project}"),
                None => "No release source".into(),
            }
        } else {
            std::env::var("DOKIME_UPDATE_FEED")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| personal.feed.clone())
                .or_else(|| option_env!("DOKIME_UPDATE_FEED").map(str::to_owned))
                .unwrap_or_else(|| concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest/download/latest.json").into())
        };
        if off {
            reason = Some("Updates disabled on this machine.".into());
        }
        Self {
            organization,
            feed,
            disabled,
            automatic: automatic && !disabled,
            reason,
        }
    }
    pub async fn address(&self) -> Result<String, String> {
        if self.disabled {
            return Err(self.reason.clone().unwrap_or_default());
        }
        match &self.organization {
            Some(policy) => super::sources::resolve(policy, super::FEED_FILE).await.map(Into::into),
            None => Ok(self.feed.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn organization_selects_the_release_source() {
        let mut policy = UpdatePolicy {
            mode: Mode::Manual,
            source: Some("managed".into()),
            ..Default::default()
        };
        policy.sources.insert(
            "managed".into(),
            Source::Direct {
                manifest: "https://updates.example.org/latest.json".into(),
                plugins: None,
            },
        );
        let selected = PolicySource::select(
            &Preferences {
                feed: Some("file:///latest.json".into()),
                ..Default::default()
            },
            Ok(Some(policy)),
        );
        assert!(!selected.automatic);
        assert_eq!(selected.feed, "https://updates.example.org/latest.json");
    }
    #[test]
    fn disabled_policy_overrides_personal_feed() {
        let selected = PolicySource::select(
            &Preferences {
                feed: Some("file:///latest.json".into()),
                ..Default::default()
            },
            Ok(Some(UpdatePolicy::default())),
        );
        assert!(selected.disabled && !selected.automatic);
        assert_ne!(selected.feed, "file:///latest.json");
    }
}
