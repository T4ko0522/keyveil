//! Untrusted request data. The protected presenter reconstructs the literal UI.
use crate::session::{Binding, PinFacts};
use keyveil_agent::{Identity, Invocation};
use keyveil_overlay::{GitContext, OverlayState, PlanTone, ReviewPlan};
use std::io;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::display::local) struct Submission {
    id: String,
    deadline: u64,
    cache: bool,
    auth_mode: Option<keyveil_core::SudoAuthMode>,
    invocation: Invocation,
    identity: Identity,
    facts: PinFacts,
    git: Option<GitContext>,
    plan: Option<ReviewPlan>,
    provider_title: Option<String>,
    provider_command: Option<String>,
}

fn denied() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn text(value: &str) -> bool {
    value.len() <= 262_144 && !value.chars().any(|c| c.is_control() && c != '\n')
}

impl Submission {
    pub(super) fn sudo_invocation(&self) -> keyveil_credentials::managed::sudo::Invocation {
        keyveil_credentials::managed::sudo::Invocation::new(
            &self.invocation.cwd,
            &self.invocation.sudo_arguments(self.cache),
        )
    }

    pub(in crate::display::local) fn new(
        id: String,
        deadline: u64,
        cache: bool,
        inv: Invocation,
        identity: Identity,
        state: OverlayState,
    ) -> io::Result<Self> {
        let facts = Binding::capture(&inv, &id, cache, deadline)?.facts()?;
        Ok(Self {
            id,
            deadline,
            cache,
            auth_mode: state.sudo_auth_mode,
            invocation: inv,
            identity,
            facts,
            git: state.git,
            plan: state.plan,
            provider_title: state
                .heading
                .filter(|_| state.sources.is_none() && state.provider_command.is_some()),
            provider_command: state.provider_command,
        })
    }

    pub(super) fn open(
        self,
        now_ms: u64,
        presenter: i32,
        sid: i32,
    ) -> io::Result<(keyveil_daemon::Launch, OverlayState)> {
        if self.id.len() != 36
            || !self.id.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
            || self.deadline <= now_ms
            || self.deadline - now_ms > 120_000
            || presenter <= 0
            || sid <= 0
            || serde_json::to_vec(&self)?.len() > 1_048_576
        {
            return Err(denied());
        }
        // Deserialize does not run Invocation::parse. Reapply its validation to
        // the exact literal arguments before using them for both UI and digest.
        let inv = &self.invocation;
        let mut args = vec!["--impact".into(), inv.impact.clone()];
        for (name, value) in [
            ("--harness", &inv.harness),
            ("--provider", &inv.provider),
            ("--model", &inv.model),
        ] {
            if let Some(value) = value {
                if value.contains('\0') {
                    return Err(denied());
                }
                args.extend([name.into(), value.clone()]);
            }
        }
        args.extend([
            "--".into(),
            inv.executable.to_str().ok_or_else(denied)?.into(),
        ]);
        args.extend(inv.arguments.clone());
        Invocation::parse(&args, inv.cwd.clone()).map_err(|_| denied())?;
        if self
            .git
            .as_ref()
            .is_some_and(|g| !text(&g.repository) || !text(&g.branch))
            || self.provider_title.as_ref().is_some_and(|s| {
                self.provider_command.is_none()
                    || s.is_empty()
                    || s.len() > 128
                    || s.chars().any(char::is_control)
            })
            || self.provider_command.as_ref().is_some_and(|s| !text(s))
        {
            return Err(denied());
        }
        if let Some(plan) = &self.plan {
            if !text(&plan.summary)
                || !text(&plan.text)
                || plan.provider.as_ref().is_some_and(|p| !text(&p.note))
            {
                return Err(denied());
            }
            let mut end = 0;
            for (range, _) in &plan.highlights {
                if range.start < end
                    || range.start >= range.end
                    || plan.text.get(range.clone()).is_none()
                {
                    return Err(denied());
                }
                end = range.end;
            }
        }
        let launch = keyveil_daemon::Launch {
            id: self.id.clone(),
            deadline_ms: self.deadline,
            cache: self.cache,
            digest: self
                .facts
                .digest(inv, &self.id, self.cache, self.deadline)?,
            presenter,
            sid,
            terminal: 0,
            generation: 0,
        };
        let mut identity = self.identity;
        for field in [
            &mut identity.harness,
            &mut identity.provider,
            &mut identity.model,
        ] {
            field.source = if field.value.is_some() {
                keyveil_agent::Source::Declared
            } else {
                keyveil_agent::Source::Unknown
            };
        }
        let mut state =
            crate::display::agent(inv, &identity, self.cache, keyveil_core::Theme::default());
        state.git = self.git;
        state.sudo_auth_mode = self.auth_mode;
        state.plan = self.plan;
        if let Some(command) = self.provider_command {
            if let Some(title) = self.provider_title {
                let prefix = if state.japanese { "申告" } else { "claimed" };
                state.heading = Some(format!("{prefix} {title}"));
                state.sources = None;
            }
            let label = if state.japanese {
                "元のコマンド"
            } else {
                "Provider command"
            };
            let plan = state.plan.get_or_insert_with(|| ReviewPlan::new(label));
            if !plan.text.is_empty() {
                plan.push(PlanTone::Plain, "\n");
            }
            plan.push(PlanTone::Source, &format!("{label} · "));
            plan.push(PlanTone::Plain, &command);
        }
        Ok((launch, state))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn supplemental_state_cannot_change_the_literal_command() {
        let inv = keyveil_agent::Invocation::parse(
            &["--impact", "test", "--", "/bin/sh", "", "a\nb"].map(String::from),
            std::env::current_dir().unwrap(),
        )
        .unwrap();
        let identity = keyveil_agent::identify(&[], None, None, None);
        let mut state = keyveil_overlay::OverlayState::new(keyveil_overlay::Scene::Success);
        state.command = "forged".into();
        state.theme.width = 1.;
        state.details = "forged".into();
        state.closed = true;
        let submission = super::Submission::new(
            "01234567-89ab-4cde-8fab-0123456789ab".into(),
            120_000,
            true,
            inv.clone(),
            identity,
            state,
        )
        .unwrap();
        let (_, state) = submission.open(1, 10, 11).unwrap();
        assert!(state.command.contains("\"\" \"a\\nb\""));
        assert!(!state.command.contains("forged"));
        assert_eq!(state.details, "test");
        assert!(!state.closed);
        assert_eq!(state.theme.width, keyveil_core::Theme::default().width);
        assert_eq!(state.scene, keyveil_overlay::Scene::Countdown);
    }

    fn request(cache: bool) -> super::Submission {
        let inv = keyveil_agent::Invocation::parse(
            &[
                "--impact",
                "literal impact",
                "--",
                "/bin/sh",
                "",
                "a\nb",
                "\"",
            ]
            .map(String::from),
            std::env::current_dir().unwrap(),
        )
        .unwrap();
        super::Submission::new(
            "01234567-89ab-4cde-8fab-0123456789ab".into(),
            120_001,
            cache,
            inv,
            keyveil_agent::identify(&[], None, None, None),
            keyveil_overlay::OverlayState::new(keyveil_overlay::Scene::Agent),
        )
        .unwrap()
    }

    #[test]
    fn sudo_auth_mode_is_typed_and_does_not_change_the_launch() {
        use keyveil_core::SudoAuthMode::*;
        let (expected, state) = request(false).open(1, 12, 13).unwrap();
        assert_eq!(state.sudo_auth_mode, None);
        for mode in [Password, Yubikey, Either, Both] {
            let mut submitted = request(false);
            submitted.auth_mode = Some(mode);
            let wire = serde_json::to_vec(&submitted).unwrap();
            let received: super::Submission = serde_json::from_slice(&wire).unwrap();
            let (launch, state) = received.open(1, 12, 13).unwrap();
            assert_eq!(state.sudo_auth_mode, Some(mode));
            assert_eq!(launch, expected);
        }
        let mut wire = serde_json::to_value(request(false)).unwrap();
        wire["auth_mode"] = serde_json::json!("custom prompt");
        assert!(serde_json::from_value::<super::Submission>(wire).is_err());
    }

    #[test]
    fn wire_roundtrip_preserves_boundaries_and_digest_for_the_execution_binding() {
        for cache in [false, true] {
            let submitted = request(cache);
            let expected = crate::session::Binding::capture(
                &submitted.invocation,
                &submitted.id,
                cache,
                submitted.deadline,
            )
            .unwrap()
            .digest;
            let encoded = serde_json::to_vec(&submitted).unwrap();
            let submitted: super::Submission = serde_json::from_slice(&encoded).unwrap();
            let (launch, state) = submitted.open(1, 12, 13).unwrap();
            assert_eq!(launch.digest, expected);
            assert_eq!(
                (
                    launch.presenter,
                    launch.sid,
                    launch.terminal,
                    launch.generation
                ),
                (12, 13, 0, 0)
            );
            assert_eq!(state.details, "literal impact");
            assert!(state.command.contains("\"\" \"a\\nb\""));
            assert_eq!(state.command.contains("-k"), !cache);
            let mut changed = request(cache);
            changed.invocation.arguments.remove(0);
            let (different, _) = changed.open(1, 12, 13).unwrap();
            assert_ne!(different.digest, expected);
        }
    }

    #[test]
    fn wire_cannot_supply_command_theme_or_state_flags() {
        for key in ["command", "theme", "closed", "hidden", "warnings"] {
            let mut wire = serde_json::to_value(request(true)).unwrap();
            wire[key] = serde_json::json!("forged");
            assert!(serde_json::from_value::<super::Submission>(wire).is_err());
        }
    }

    #[test]
    fn nh_review_survives_transport_without_changing_the_approved_command() {
        use crate::display::review;
        use keyveil_agent::preview::{Binding, ProviderPlan};
        let original = request(false);
        let (expected, mut state) = request(false).open(1, 12, 13).unwrap();
        let plan = ProviderPlan::bind(
            &Binding::new(&original.id, &original.invocation),
            &review::provider_tests::Fixture,
        )
        .unwrap();
        state.heading = Some("nh os switch".into());
        state.sudo_auth_mode = Some(keyveil_core::SudoAuthMode::Both);
        state.sources = None;
        review::attach(
            &mut state,
            &original.invocation,
            &original.id,
            None,
            Some(plan),
        );
        let command = state.command.clone();
        let submitted = super::Submission::new(
            original.id,
            original.deadline,
            false,
            original.invocation,
            original.identity,
            state,
        )
        .unwrap();
        let mut wire = Vec::new();
        super::super::wire::write(&mut wire, &submitted).unwrap();
        let received: super::Submission = super::super::wire::read(&mut &wire[..]).unwrap();
        let (launch, ui) = received.open(1, 12, 13).unwrap();
        assert_eq!(launch, expected);
        assert_eq!(ui.command, command);
        assert_eq!(ui.sudo_auth_mode, Some(keyveil_core::SudoAuthMode::Both));
        let title = ui.heading.unwrap();
        assert!(title == "申告 nh os switch" || title == "claimed nh os switch");
        let plan = ui.plan.unwrap();
        assert!(plan.text.contains("nh os switch --ask .#desktop"));
        assert!(plan.text.contains("hm_keyveilconfig.toml"));
        assert_eq!(plan.provider.unwrap().size, Some((18_874_368, 5_872_026)));
    }

    #[test]
    fn provider_preview_is_supplementary_and_cannot_fold_away_literal_sudo() {
        let mut submitted = request(false);
        submitted.provider_command = Some("nh os switch".into());
        let mut plan = keyveil_overlay::ReviewPlan::new("Package diff");
        plan.push(keyveil_overlay::PlanTone::Added, "é");
        submitted.plan = Some(plan);
        let (_, state) = submitted.open(1, 12, 13).unwrap();
        assert!(state.command.starts_with("sudo "));
        assert!(state.provider_command.is_none());
        assert!(state.plan.unwrap().text.contains("nh os switch"));
    }

    #[test]
    fn malformed_preview_ranges_and_control_characters_are_rejected() {
        let mut submitted = request(false);
        submitted.provider_title = Some("nh\nswitch".into());
        submitted.provider_command = Some("nh os switch".into());
        assert!(submitted.open(1, 12, 13).is_err());
        for range in [0..3, 1..2, std::ops::Range { start: 2, end: 1 }, 0..0] {
            let mut submitted = request(false);
            let mut plan = keyveil_overlay::ReviewPlan::new("summary");
            plan.text = "é".into();
            plan.highlights
                .push((range, keyveil_overlay::PlanTone::Added));
            submitted.plan = Some(plan);
            assert!(submitted.open(1, 12, 13).is_err());
        }
        let mut submitted = request(false);
        let mut plan = keyveil_overlay::ReviewPlan::new("summary");
        plan.text = "abcd".into();
        plan.highlights = vec![
            (0..3, keyveil_overlay::PlanTone::Added),
            (2..4, keyveil_overlay::PlanTone::Removed),
        ];
        submitted.plan = Some(plan);
        assert!(submitted.open(1, 12, 13).is_err());
        for command in ["bad\u{1b}[0m".into(), "x".repeat(262_145)] {
            let mut submitted = request(false);
            submitted.provider_command = Some(command);
            assert!(submitted.open(1, 12, 13).is_err());
        }
    }

    #[test]
    fn deadline_uuid_and_deserialized_invocation_are_validated() {
        assert!(request(false).open(1, 12, 13).is_ok());
        assert!(request(false).open(0, 12, 13).is_err());
        assert!(request(false).open(120_001, 12, 13).is_err());
        assert!(request(false).open(120_002, 12, 13).is_err());
        for id in [
            "",
            "0123456789ab-4cde-8fab-0123456789ab",
            "g1234567-89ab-4cde-8fab-0123456789ab",
        ] {
            let mut submitted = request(false);
            submitted.id = id.into();
            assert!(submitted.open(1, 12, 13).is_err());
        }
        let mut submitted = request(false);
        submitted.invocation.impact.clear();
        assert!(submitted.open(1, 12, 13).is_err());
        let mut submitted = request(false);
        submitted.invocation.executable = "relative".into();
        assert!(submitted.open(1, 12, 13).is_err());
        let mut submitted = request(false);
        submitted.invocation.arguments.push("nul\0".into());
        assert!(submitted.open(1, 12, 13).is_err());
    }

    #[test]
    fn codex_model_origin_changes_neither_heading_nor_launch() {
        let (expected, _) = request(false).open(1, 12, 13).unwrap();
        let settings = keyveil_agent::identify_sessions(
            &[("codex".into(), vec!["-m".into(), "gpt-5.5".into()])],
            None,
            None,
            None,
        );
        let mut call = settings.clone();
        call.model_origin = Some(keyveil_agent::ModelOrigin::ToolCall);
        let claim = keyveil_agent::identify(&["codex".into()], None, None, Some("gpt-5.5"));
        for identity in [settings, call, claim] {
            let mut submitted = request(false);
            submitted.identity = identity;
            let wire = serde_json::to_vec(&submitted).unwrap();
            let received: super::Submission = serde_json::from_slice(&wire).unwrap();
            let (launch, state) = received.open(1, 12, 13).unwrap();
            let heading = if state.japanese {
                "申告 gpt-5.5"
            } else {
                "claimed gpt-5.5"
            };
            assert_eq!(state.heading.as_deref(), Some(heading));
            assert_eq!(state.model_id.as_deref(), Some("gpt-5.5"));
            assert_eq!(launch, expected);
        }
    }

    #[test]
    fn public_identity_cannot_claim_verified_provenance() {
        let mut submitted = request(false);
        submitted.identity.model.value = Some("public-model".into());
        submitted.identity.model.source = keyveil_agent::Source::Detected;
        let (_, state) = submitted.open(1, 12, 13).unwrap();
        let heading = state.heading.unwrap();
        assert!(heading.contains("public-model"));
        assert!(heading.starts_with("claimed ") || heading.starts_with("申告 "));
    }
}
