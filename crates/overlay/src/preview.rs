use crate::{GitContext, OverlayState, PlanTone, ProviderSummary, ReviewPlan, Scene};
use keyveil_core::SudoAuthMode;
use rune::{AppSpec, Color, Cx, El, col, row, spacer, text};
use std::time::Duration;

fn view(state: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    let panel = crate::ui::view(state, cx);
    if state.sudo_review.is_none() {
        return panel;
    }
    // There is no presenter in a preview. Dismiss before the field can submit an answer.
    panel.on_key_preview(|s: &mut OverlayState, event, _| {
        if event.key != rune::Key::Enter || !s.secret.is_focused() {
            return false;
        }
        s.end_sudo_password();
        true
    })
}

fn bar_preview(state: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    let bar = row()
        .w_full()
        .h(40.)
        .items_center()
        .px(18.)
        .fill(Color {
            r: 0.01,
            g: 0.21,
            b: 0.24,
            a: 1.,
        })
        .color(Color::WHITE)
        .child(text("01    02    03"))
        .child(spacer())
        .child(text("100%     13:36"));
    col()
        .w_full()
        .h_full()
        .fill(Color {
            r: 0.09,
            g: 0.57,
            b: 0.55,
            a: 1.,
        })
        .child(bar)
        .child(view(state, cx).pin(Some(0.), Some(0.), None, None))
}

fn long_command(s: &mut OverlayState) {
    s.scene = Scene::Agent;
    s.heading =
        Some("日本語の非常に長いモデル名とハーネス名、English model provider long heading".into());
    s.sources = Some(("Codex".into(), "OpenAI".into()));
    s.details = "模擬要求 · 認証と実行は行いません\n引数を表示".into();
    s.directory = Some("/tmp".into());
    s.command = String::from("sudo -k -- /usr/bin/printf");
    for i in 0..30 {
        s.command
            .push_str(&format!(" \"日本語 English argument {i}\""));
    }
}

fn agent_preview(s: &mut OverlayState) {
    s.scene = Scene::Agent;
    s.sources = Some(("Codex".into(), "OpenAI".into()));
    s.heading = Some("GPT-5.5".into());
    s.details = "模擬要求 · 認証と実行は行いません\nメッセージを表示".into();
    s.directory = Some("/tmp".into());
    s.command = r#"sudo -k -- /usr/bin/printf "hello" """#.into();
}

fn nh_preview(s: &mut OverlayState) {
    nh_changes(s, false);
}

fn sudo_auth_preview(s: &mut OverlayState, mode: SudoAuthMode) {
    s.japanese = true;
    s.sudo_auth_mode = Some(mode);
    if matches!(mode, SudoAuthMode::Password | SudoAuthMode::Both) && s.begin_sudo_password() {
        s.secret = rune::SecretInput::new("••••••••");
        s.secret.set_focused(true);
        s.focused = true;
    }
}

fn agent_auth_preview(s: &mut OverlayState, mode: SudoAuthMode) {
    agent_preview(s);
    s.heading = Some("申告 GPT-5.5".into());
    if let Some((harness, provider)) = &mut s.sources {
        harness.prefix = "申告 ";
        provider.prefix = "申告 ";
    }
    s.details = "管理者権限で実行したときのユーザー ID を確認します".into();
    s.directory = Some("/home/demo/project".into());
    s.command = r#"sudo "-k" "-A" "--" "/run/current-system/sw/bin/id" "-u""#.into();
    sudo_auth_preview(s, mode);
}

fn nh_password_preview(s: &mut OverlayState) {
    nh_preview(s);
    s.heading = Some("申告 nh os switch".into());
    s.sources = None;
    s.details = "NixOS の構成を現在のシステムと次回起動に適用します".into();
    // The broker keeps the literal sudo invocation and appends the plugin command to the plan.
    if let (Some(plan), Some(command)) = (&mut s.plan, s.provider_command.take()) {
        plan.summary = "パッケージ差分 2 件".into();
        if let Some(provider) = &mut plan.provider {
            provider.note = "Provider · nh os switch · 取得後に変わる場合があります".into();
        }
        plan.push(PlanTone::Source, "\n元のコマンド · ");
        plan.push(PlanTone::Plain, &command);
    }
    s.event(crate::Event::ToggleCommand);
    sudo_auth_preview(s, SudoAuthMode::Both);
}

fn nh_changes(s: &mut OverlayState, version: bool) {
    agent_preview(s);
    s.japanese = false;
    s.details = "Activate the NixOS configuration now and on next boot".into();
    s.directory = Some("/home/demo/dotfiles".into());
    s.git = Some(GitContext {
        repository: "dotfiles".into(),
        branch: "master".into(),
    });
    s.provider_command = Some("nh os switch".into());
    s.command = r#"sudo "-k" "-A" "--" "/nix/store/example-nh/bin/nh" "__privileged" "{\"op\":{\"NixosActivate\":{\"action\":\"Switch\",\"system\":\"/nix/store/example-nixos-system-desktop\"}}}""#.into();
    let (summary, size, elapsed) = if version {
        (
            "Package diff (3)",
            (18_874_368, 5_872_026),
            Duration::from_secs(83),
        )
    } else {
        (
            "Package diff (2)",
            (2456, 2152),
            Duration::from_millis(8200),
        )
    };
    let mut plan = ReviewPlan::new(summary);
    plan.provider = Some(ProviderSummary {
        note: "Provider · nh os switch · State may change".into(),
        size: Some(size),
        elapsed: Some(elapsed),
    });
    plan.push(PlanTone::Removed, "- hm_keyveilconfig.toml");
    plan.push(PlanTone::Added, "\n+ keyveil-config.toml");
    if version {
        add_version_change(&mut plan);
    }
    s.plan = Some(plan);
    s.event(crate::Event::TogglePlan);
}

fn add_version_change(plan: &mut ReviewPlan) {
    plan.push(PlanTone::Plain, "\n  ");
    plan.push(PlanTone::Target, "neovim");
    plan.push(PlanTone::Plain, "  ");
    plan.push(PlanTone::Removed, "0.10.4");
    plan.push(PlanTone::Muted, " → ");
    plan.push(PlanTone::Added, "0.11.0");
    plan.push(PlanTone::Muted, " · ");
    plan.push(PlanTone::Added, "+12.4 MiB");
}

fn demo(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    use crate::Event;
    let now = crate::ui::live_time(s, now);
    if s.closed {
        return crate::ui::poll(s, now, tx);
    }
    let collapsed = s.collapsed;
    match s.scene {
        Scene::Touch if now >= 2.8 => agent_preview(s),
        Scene::Touch if now >= 1.8 => s.event(Event::TouchConfirmed),
        Scene::Agent if now >= 6.2 => {
            s.scene = Scene::Running;
            s.sources = None;
            s.heading = None;
            s.details.clear();
            s.directory = None;
            s.command.clear();
            s.collapsed = false;
        }
        Scene::Agent if s.collapsed != (4.2..5.0).contains(&now) => s.event(Event::ToggleCollapse),
        Scene::Running if now >= 7.6 => s.scene = Scene::Success,
        _ => (),
    }
    if s.theme.animation {
        tx.animated();
    }
    tx.wake_after(std::time::Duration::ZERO);
    crate::ui::poll(s, now, tx) || s.collapsed != collapsed
}

fn preview_sources(s: &mut OverlayState, harness: &str, provider: &str) {
    s.scene = Scene::Agent;
    s.collapsed = true;
    s.sources = Some((harness.into(), provider.into()));
    s.heading = Some(provider.into());
}

pub(crate) fn key_confirmation(state: &mut OverlayState, source: &str, japanese: bool) {
    state.scene = Scene::Confirm;
    state.japanese = japanese;
    state.heading = Some(format!(
        "{source} · {}",
        if japanese { "確認" } else { "Confirm" }
    ));
    let question = if japanese {
        "この鍵の使用を許可しますか？"
    } else {
        "Allow use of this key?"
    };
    state.details = format!("{question}\nTest User <demo@example.org>");
    state.confirm_label.clear();
    state.cancel_label.clear();
}

fn ssh_preview(state: &mut OverlayState) {
    state.scene = Scene::Secret;
    state.operation = Some(crate::CredentialOperation::Ssh);
    state.japanese = false;
    state.heading = Some("SSH · Secret input".into());
    state.details = "Enter passphrase for key '/run/user/1000/kv-ssh.example/test_key':".into();
    state.keyboard.layout = Some("Japanese".into());
    state.keyboard.method = Some(crate::ui::keyboard::InputMethod::Direct);
}

fn ssh_demo(state: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    let now = crate::ui::live_time(state, now);
    if state.closed {
        return crate::ui::poll(state, now, tx);
    }
    if state.scene == Scene::Secret {
        state.focused = now >= 0.45;
        state.secret.set_focused(state.focused);
        let count = (((now - 0.5) * 8.) as usize).min(8);
        while state.secret.len() < count {
            state.secret.insert("x");
        }
        if now >= 1.8 {
            state.submit_credential();
            drop(state.take_answer());
        }
    }
    if state.scene == Scene::Running && now >= 2.6 {
        state.finish_operation();
    }
    tx.wake_after(std::time::Duration::ZERO);
    crate::ui::poll(state, now, tx);
    true
}

fn signed(state: &mut OverlayState) {
    *state = OverlayState::completed_operation(
        crate::CredentialOperation::Gpg,
        state.theme.clone(),
        true,
    );
}

fn overlay_state(name: &str) -> Result<OverlayState, String> {
    let mut state = OverlayState::new(Scene::Touch);
    match name {
        "agent" => agent_preview(&mut state),
        "touch" => (),
        "signed" => signed(&mut state),
        _ => return Err("Usage: keyveil-preview --overlay agent|touch|signed".into()),
    }
    Ok(state)
}

pub fn run(args: impl IntoIterator<Item = String>) -> Result<(), String> {
    let mut args = args.into_iter().peekable();
    let config = keyveil_core::Config::load().map_err(|e| e.to_string())?;
    if args.next_if(|arg| arg == "--overlay").is_some() {
        let name = args
            .next()
            .filter(|_| args.next().is_none())
            .unwrap_or_default();
        let mut state = overlay_state(&name)?;
        state.theme = config.theme;
        return crate::ui::launch(state, config.overlay, |overlay, app| {
            // The preview has no daemon lease loop to end the windowless app.
            std::thread::spawn(move || {
                loop {
                    let quit = app.clone();
                    overlay.update_if(move |state, _| {
                        if crate::ui::finished(state) {
                            quit.quit();
                        }
                        false
                    });
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
        });
    }
    let mut state = OverlayState::new(Scene::Touch);
    state.theme = config.theme;
    let size = crate::ui::overlay_size(&state.theme);
    let bar = args.next_if(|arg| arg == "--bar").is_some();
    let ssh_mode = args.next_if(|arg| arg == "--ssh-demo").is_some();
    if ssh_mode {
        ssh_preview(&mut state);
    }
    let demo_mode = args.next_if(|arg| arg == "--demo").is_some();
    let args = args.collect::<Vec<_>>();
    let scripted = args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--snap" | "--frames" | "--at" | "--start"));
    let fonts = crate::ui::fonts()?;
    crate::ui::shaders::register();
    rune::App::new(AppSpec::<OverlayState> {
        families: crate::ui::FONT_FAMILIES,
        fonts,
        poll: Some(if ssh_mode {
            ssh_demo
        } else if demo_mode {
            demo
        } else if scripted {
            crate::ui::poll
        } else {
            crate::ui::poll_live
        }),
        scenes: &[
            ("touch", |s| s.scene = Scene::Touch),
            ("check", |s| s.event(crate::Event::TouchConfirmed)),
            ("agent", agent_preview),
            ("agent-password", |s| agent_auth_preview(s, SudoAuthMode::Password)),
            ("agent-yubikey", |s| agent_auth_preview(s, SudoAuthMode::Yubikey)),
            ("agent-either", |s| agent_auth_preview(s, SudoAuthMode::Either)),
            ("nh", nh_preview),
            ("nh-password", nh_password_preview),
            ("nh-version", |s| nh_changes(s, true)),
            ("nh-flake", |s| {
                nh_preview(s);
                s.provider_command = Some("nh os switch --ask .#desktop".into());
            }),
            ("nh-expanded", |s| {
                nh_preview(s);
                s.event(crate::Event::TogglePlan);
                s.event(crate::Event::ToggleCommand);
            }),
            ("plan", |s| {
                agent_preview(s);
                s.details = "ログの閲覧を所有者だけに制限".into();
                let prefix = "sudo \"-k\" \"-A\" \"--\" \"/bin/chmod\" ";
                let mode = "\"600\"";
                s.command = format!("{prefix}{mode} \"app.log\"");
                s.warnings.push(prefix.len()..prefix.len() + mode.len());
                let mut plan = ReviewPlan::new("⚠ 要確認");
                plan.push(PlanTone::Source, "Native");
                plan.push(PlanTone::Plain, " · app.log  0644 → 0600\n");
                plan.push(PlanTone::Warning, "AI による申告");
                plan.push(PlanTone::Plain, " · app.log  chmod 0600");
                s.plan = Some(plan);
                s.event(crate::Event::TogglePlan);
            }),
            ("waiting", |s| {
                s.waiting = Some(crate::Waiting {
                    queued: 2,
                    elapsed_seconds: 15.,
                    deadline_seconds: Some(60.),
                });
            }),
            ("hover", |s| {
                agent_preview(s);
                s.event(crate::Event::ToggleCollapse);
                s.event(crate::Event::Hover(true));
            }),
            ("codex", |s| preview_sources(s, "Codex", "OpenAI")),
            ("claude", |s| preview_sources(s, "Claude Code", "Anthropic")),
            ("gemini", |s| preview_sources(s, "Gemini CLI", "Google")),
            ("router", |s| preview_sources(s, "OpenCode", "OpenRouter")),
            ("ollama", |s| preview_sources(s, "OpenCode", "Ollama")),
            ("lmstudio", |s| preview_sources(s, "OpenCode", "LM Studio")),
            ("azure", |s| preview_sources(s, "OpenCode", "Azure")),
            ("deepseek", |s| preview_sources(s, "OpenCode", "DeepSeek")),
            ("keyboard", |s| {
                s.scene = Scene::Secret;
                s.keyboard.layout = Some("Japanese".into());
                s.keyboard.caps_lock = Some(true);
            }),
            ("secret", |s| {
                s.scene = Scene::Secret;
                s.secret = rune::SecretInput::new("preview-only");
            }),
            ("gpg-pin", |s| {
                s.scene = Scene::Secret;
                s.heading = Some("GnuPG · 秘密入力".into());
                s.details = "カードをアンロックしてください\n番号: demo\n保持者: Demo User\nカウンター: 100".into();
                s.secret_label = "PIN".into();
                s.pin_notice = Some("残された試行回数: 2".into());
            }),
            ("confirm", |s| s.scene = Scene::Confirm),
            ("ssh-confirm-ja", |s| key_confirmation(s, "SSH", true)),
            ("ssh-confirm-en", |s| key_confirmation(s, "SSH", false)),
            ("gpg-confirm-ja", |s| key_confirmation(s, "GnuPG", true)),
            ("gpg-confirm-en", |s| key_confirmation(s, "GnuPG", false)),
            ("collapsed", |s| {
                s.sources = Some(("Codex".into(), "OpenAI".into()));
                s.heading = Some("GPT-5.5".into());
                s.scene = Scene::Agent;
                s.collapsed = true;
            }),
            ("countdown", |s| s.scene = Scene::Countdown),
            ("running", |s| s.scene = Scene::Running),
            ("success", |s| s.scene = Scene::Success),
            ("signed", signed),
            ("error", |s| s.scene = Scene::Error),
            ("unknown", |s| s.scene = Scene::Unknown),
            ("long", long_command),
            ("expanded", |s| {
                long_command(s);
                s.command_open = true;
            }),
            ("english", |s| {
                s.scene = Scene::Agent;
                s.japanese = false;
            }),
        ],
        ..AppSpec::new(
            "Keyveil preview",
            if bar {
                (size.0.max(1024.), size.1)
            } else {
                size
            },
            || OverlayState::new(Scene::Touch),
            if bar { bar_preview } else { view },
        )
    })
    .with_state(state)
    .args(args)
    .run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Touch};

    #[test]
    fn sudo_previews_discard_input_on_enter_without_storing_an_answer() {
        for plugin in [false, true] {
            let mut state = OverlayState::new(Scene::Touch);
            state.theme.animation = false;
            if plugin {
                nh_password_preview(&mut state);
            } else {
                agent_auth_preview(&mut state, SudoAuthMode::Password);
            }
            let size = crate::ui::overlay_size(&state.theme);
            let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(true, 1.));
            rt.frame(0.);
            let (x, y) = rt.find("secret").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.02);
            rt.key(rune::KeyEvent::from(rune::Key::Enter));
            rt.frame(0.04);
            assert!(!rt.state.has_answer());
            assert!(rt.state.secret.is_empty());
            assert_eq!(rt.state.scene, Scene::Agent);
            assert!(rt.find("secret-field").is_none());
            assert!(rt.find("command-block").is_some());
        }
    }

    #[test]
    fn sudo_previews_keep_the_review_and_mask_askpass_input() {
        use SudoAuthMode::*;
        // The code font determines how many lines the expanded nh command occupies.
        let fonts = crate::ui::fonts().unwrap();
        for (mode, scene) in [
            (Password, Scene::Secret),
            (Both, Scene::Secret),
            (Yubikey, Scene::Agent),
            (Either, Scene::Agent),
        ] {
            let mut state = OverlayState::new(Scene::Touch);
            state.theme.animation = false;
            if mode == Both {
                nh_password_preview(&mut state);
            } else {
                agent_auth_preview(&mut state, mode);
            }
            assert_eq!(state.sudo_auth_mode, Some(mode));
            assert_eq!(state.scene, scene);
            assert_eq!(state.secret.is_empty(), scene != Scene::Secret);
            assert!(state.japanese && !state.secret.is_revealed());
            assert!(state.command.contains("\"-A\""));
            let size = crate::ui::overlay_size(&state.theme);
            let text = rune::text::TextSystem::new(fonts, crate::ui::FONT_FAMILIES);
            let mut rt =
                rune::Runtime::with_text(state, view, size, rune::Env::new(true, 1.), text);
            rt.frame(0.);
            assert_eq!(rt.find("secret-field").is_some(), scene == Scene::Secret);
            assert!(rt.find("command-block").is_some());
            assert_eq!(rt.find("sudo-auth-mode").is_some(), mode != Yubikey);
            assert_eq!(rt.find("sudo-auth-icon").is_some(), mode != Yubikey);
            if mode == Both {
                assert!(rt.state.provider_command.is_none());
                assert!(rt.state.command.contains("__privileged"));
                let plan = rt.state.plan.as_ref().unwrap();
                assert!(plan.text.ends_with("元のコマンド · nh os switch"));
                let elements = rt.elements();
                let bottom = |key| {
                    let [_, y, _, h] = elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap()
                        .rect;
                    y + h
                };
                let plan_end = bottom("plan-text");
                let viewport_end = bottom("details");
                assert!(
                    plan_end <= viewport_end + 1.,
                    "plan ends at {plan_end}, viewport ends at {viewport_end}"
                );
                assert!(bottom("secret-field") < bottom("body"));
                assert!(bottom("body") <= size.1);
            } else {
                assert!(rt.find("agent-model").is_some());
            }
        }
    }

    #[test]
    fn nh_metrics_follow_the_note_and_wrap_before_the_changes() {
        for (width, font_size) in [(604., 12.), (380., 20.)] {
            let mut state = OverlayState::new(Scene::Agent);
            state.theme.animation = false;
            state.theme.width = width;
            state.theme.font_size = font_size;
            nh_preview(&mut state);
            let size = crate::ui::overlay_size(&state.theme);
            let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(true, 1.));
            rt.frame(0.);
            let elements = rt.elements();
            let item = |key| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
            };
            let note = item("provider-note");
            let sizes = item("provider-size");
            let clock = item("provider-clock");
            let elapsed = item("provider-elapsed");
            assert_eq!(sizes.text.as_deref(), Some("+2.4 KiB / -2.1 KiB"));
            assert_eq!(elapsed.text.as_deref(), Some("8.2s"));
            if width > 400. {
                assert_eq!(note.rect[1], sizes.rect[1]);
                assert!(note.rect[0] + note.rect[2] < sizes.rect[0]);
            } else {
                assert!(sizes.rect[1] >= note.rect[1] + note.rect[3] - 1.);
            }
            assert_eq!(clock.rect[1], elapsed.rect[1]);
            assert!(clock.rect[0] + clock.rect[2] < elapsed.rect[0]);
            assert!(elapsed.rect[0] + elapsed.rect[2] <= size.0 - 40. + 1.);
            assert!(item("plan-text").rect[1] >= elapsed.rect[1] + elapsed.rect[3] - 1.);
        }
    }

    #[test]
    fn nh_summary_and_provider_note_follow_the_normal_text_color() {
        let mut state = OverlayState::new(Scene::Agent);
        state.theme.animation = false;
        nh_preview(&mut state);
        let size = crate::ui::overlay_size(&state.theme);
        let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(true, 1.));
        rt.frame(0.);
        let elements = rt.elements();
        let color = |prefix: &str| {
            elements
                .iter()
                .find(|e| e.text.as_deref().is_some_and(|s| s.starts_with(prefix)))
                .unwrap()
                .text_color
                .unwrap()
        };
        let normal = color("Activate the NixOS");
        assert_eq!(color("Package diff (2)"), normal);
        assert_eq!(color("Provider · nh os switch · State may change"), normal);
    }

    #[test]
    fn key_confirmation_preserves_identity_in_both_languages() {
        for source in ["SSH", "GnuPG"] {
            for (japanese, question, title) in [
                (true, "この鍵の使用を許可しますか？", "確認"),
                (false, "Allow use of this key?", "Confirm"),
            ] {
                let mut state = OverlayState::new(Scene::Touch);
                key_confirmation(&mut state, source, japanese);
                assert_eq!(state.scene, Scene::Confirm);
                assert_eq!(state.japanese, japanese);
                assert_eq!(
                    state.heading.as_deref(),
                    Some(format!("{source} · {title}").as_str())
                );
                assert_eq!(
                    state.details,
                    format!("{question}\nTest User <demo@example.org>")
                );
                assert!(state.confirm_label.is_empty() && state.cancel_label.is_empty());
            }
        }
    }

    #[test]
    fn ssh_preview_covers_each_configured_integer_size() {
        for size in 8..=20 {
            let mut state = OverlayState::new(Scene::Touch);
            state.theme.font_size = size as f32;
            ssh_preview(&mut state);
            let mut tx = rune::Tx::default();
            ssh_demo(&mut state, 0., &mut tx);
            ssh_demo(&mut state, 1.4, &mut tx);
            assert_eq!(state.scene, Scene::Secret);
            assert!(!state.secret.is_empty() && !state.secret.is_revealed());
            ssh_demo(&mut state, 1.9, &mut tx);
            assert_eq!(state.scene, Scene::Running);
            assert!(state.secret.is_empty() && state.take_answer().is_none());
            ssh_demo(&mut state, 2.7, &mut tx);
            assert_eq!(state.scene, Scene::Success);
            ssh_demo(&mut state, 4.3, &mut tx);
            assert!(crate::ui::finished(&state));
            assert_eq!(state.theme.font_size, size as f32);
        }
    }

    #[test]
    fn demo_starts_at_touch_even_after_slow_startup() {
        let mut state = OverlayState::new(Scene::Touch);
        demo(&mut state, 4., &mut rune::Tx::default());
        assert_eq!(state.scene, Scene::Touch);
        assert_eq!(state.touch, Touch::Waiting);
        demo(&mut state, 6., &mut rune::Tx::default());
        assert_eq!(state.touch, Touch::Confirmed);
    }

    #[test]
    fn signing_preview_uses_the_success_animation_and_closes() {
        let mut state = overlay_state("signed").unwrap();
        assert_eq!(state.scene, Scene::Success);
        assert!(state.heading.as_deref().unwrap().starts_with("GnuPG"));
        state.tick(0.);
        state.tick(1.5);
        assert!(crate::ui::finished(&state));
    }

    #[test]
    fn overlay_waits_until_dismissed() {
        for (name, scene) in [("agent", Scene::Agent), ("touch", Scene::Touch)] {
            let mut state = overlay_state(name).unwrap();
            state.tick(0.);
            state.tick(600.);
            assert_eq!(state.scene, scene);
            assert_eq!(state.touch, Touch::Waiting);
            assert!(!state.closed);
            if scene == Scene::Agent {
                assert!(state.sources.is_some());
                assert!(!state.command.is_empty());
            }
            state.event(Event::Close);
            assert!(state.closed);
        }
        assert!(overlay_state("demo").is_err());
    }

    #[test]
    fn command_corner_stays_dark_during_panel_expansion() {
        crate::ui::shaders::register();
        // Rune falls back to CPU without an adapter. Reproducing #18 requires a GPU.
        let mut state = overlay_state("agent").unwrap();
        state.collapsed = true;
        let size = crate::ui::overlay_size(&state.theme);
        let (tx, rx) = std::sync::mpsc::channel();
        rune::App::new(AppSpec {
            poll: Some(|s: &mut OverlayState, now, tx| {
                let expand = s.collapsed && now >= 0.75;
                if expand {
                    tx.animated();
                    s.event(Event::ToggleCollapse);
                }
                crate::ui::poll(s, now, tx) || expand
            }),
            ..AppSpec::new("Expansion", size, || OverlayState::new(Scene::Agent), view)
        })
        .with_state(state)
        .args(["--start", "0.75", "--frames", "36", "--scale", "2"].map(String::from))
        .on_captured_frame(move |frame| {
            // The top 10 points of the block contain only the rounded background.
            let peak = frame
                .rgba
                .chunks_exact(frame.width as usize * 4)
                .skip(100 * 2)
                .take(10 * 2)
                .flat_map(|row| row[36 * 2 * 4..76 * 2 * 4].as_chunks::<4>().0)
                .flat_map(|p| p[..3].iter().copied())
                .max()
                .unwrap();
            tx.send(peak).unwrap();
            Ok(())
        })
        .try_run()
        .unwrap();
        let peaks: Vec<_> = rx.try_iter().collect();
        assert_eq!(peaks.len(), 36);
        assert!(peaks.iter().all(|&v| v <= 32), "{peaks:?}");
        assert!(peaks.iter().any(|&v| (1..32).contains(&v)), "{peaks:?}");
        assert_eq!(peaks.last(), Some(&32));
    }
}
