{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.keyveil;
  claudeHooks = cfg.claudePreToolUse || cfg.claudeModelDisplay;
  claudeOption = if cfg.claudePreToolUse then "claudePreToolUse" else "claudeModelDisplay";
  commandHook = args: {
    hooks = [
      {
        type = "command";
        command = "${lib.getExe' cfg.package "keyveil"} ${args}";
      }
    ];
  };
  preToolUse =
    client:
    lib.mkAfter [
      ((commandHook "pre-tool-use ${client}") // { matcher = "Bash"; })
    ];
  opencodePlugins = "${cfg.package}/share/keyveil/integrations/opencode";
  settingsFormat = pkgs.formats.toml { };
  sudoAskpass = lib.getExe' cfg.package "keyveil-sudo-askpass";
  enableSudoAlias = cfg.sudoAskpass && cfg.sudoAlias;
  sudoAliasInit = lib.mkIf enableSudoAlias (
    lib.mkAfter ''
      if [[ $- == *i* && -n ''${WAYLAND_DISPLAY:-}
            && -z ''${SSH_CONNECTION:-} && -z ''${SSH_CLIENT:-} && -z ''${SSH_TTY:-}
            && ''${SUDO_ASKPASS:-} == ${lib.escapeShellArg sudoAskpass} && -x "$SUDO_ASKPASS" ]] \
         && ! alias sudo >/dev/null 2>&1 && ! typeset -f sudo >/dev/null 2>&1; then
        alias sudo='sudo -A'
      fi
    ''
  );
  agent = description: service: {
    Unit = {
      Description = "Keyveil ${description}";
      PartOf = [ "graphical-session.target" ];
      # Prevent the target's implicit ordering from making it wait for this agent.
      After = [
        "graphical-session.target"
        "keyveild.service"
      ];
      Requires = [ "keyveild.service" ];
    };
    Service = service // {
      UMask = "0077";
    };
    Install.WantedBy = [ "graphical-session.target" ];
  };
in
{
  imports = [
    (lib.mkRemovedOptionModule [ "services" "keyveil" "systemdPasswordAgent" ] ''
      The user-scoped password agent was removed because requests cannot authenticate their issuer.
      Remove this option from your configuration.
    '')
  ];
  options.services.keyveil = {
    enable = lib.mkEnableOption "Keyveil";
    settings = lib.mkOption {
      type = settingsFormat.type;
      default = { };
      description = ''
        Settings written to `$XDG_CONFIG_HOME/keyveil/config.toml`.
        Leave empty to manage the file separately.
      '';
    };
    gitSigning = {
      openpgp = lib.mkEnableOption "Keyveil for OpenPGP Git signing";
      ssh = lib.mkEnableOption "Keyveil for SSH Git signing";
    };
    pinentry = lib.mkEnableOption "GnuPG clients for Keyveil managed Pinentry";
    sshAskpass = lib.mkEnableOption "managed SSH and ssh-add aliases (requires the system credential broker)";
    claudePreToolUse = lib.mkEnableOption "Keyveil PreToolUse for Claude Code";
    claudeModelDisplay = lib.mkEnableOption "Claude Code session hooks for Keyveil model display";
    codexPreToolUse = lib.mkEnableOption "Keyveil PreToolUse for Codex";
    opencodeModelDisplay = lib.mkEnableOption "OpenCode plugin for Keyveil model display";
    opencodePreToolUse = lib.mkEnableOption "Keyveil PreToolUse for OpenCode";
    installSkill = lib.mkEnableOption "Keyveil Agent Skill";
    gitAskpass = lib.mkEnableOption "managed Git HTTPS for registered repositories (requires the system credential broker)";
    sudoAskpass = lib.mkEnableOption "Keyveil AskPass for sudo -A";
    sudoAlias = lib.mkEnableOption "a local interactive Wayland sudo -A alias with Keyveil sudoAskpass";
    polkitAgent = lib.mkEnableOption "Keyveil Polkit authentication agent";
    gnomeKeyring = lib.mkEnableOption "Keyveil GNOME Keyring system prompter (GCR 4)";
    systemdPasswordAgentSystemWide = lib.mkEnableOption "Keyveil for system-wide systemd password requests";
    package = lib.mkOption {
      type = lib.types.package;
      description = "Keyveil package containing keyveild and keyveil";
    };
  };
  config = lib.mkIf cfg.enable {
    xdg.dataFile."keyveil/skills/keyveil-sudo/SKILL.md" = lib.mkIf cfg.installSkill {
      source = "${cfg.package}/share/keyveil/skills/keyveil-sudo/SKILL.md";
    };
    warnings = lib.optional cfg.pinentry "Keyveil Pinentry requires the system credential broker. Use keyveil-gpg for signing and decryption. The desktop gpg-agent is unchanged.";
    assertions = [
      {
        assertion = !claudeHooks || config.programs.claude-code.enable;
        message = "services.keyveil.${claudeOption} requires programs.claude-code.enable.";
      }
      {
        assertion = !claudeHooks || !config.programs.claude-code.mutableSettings;
        message = "services.keyveil.${claudeOption} requires immutable Claude Code settings so disabling it removes the hook.";
      }
      {
        assertion = !claudeHooks || !(config.programs.claude-code.settings.disableAllHooks or false);
        message = "services.keyveil.${claudeOption} requires Claude Code hooks to remain enabled.";
      }
      {
        assertion = !cfg.codexPreToolUse || config.programs.codex.enable;
        message = "services.keyveil.codexPreToolUse requires programs.codex.enable.";
      }
    ];
    programs.claude-code.settings.hooks = {
      PreToolUse = lib.mkIf cfg.claudePreToolUse (preToolUse "claude");
    }
    // lib.genAttrs [ "SessionStart" "PostModelSwitch" "SessionEnd" ] (
      _: lib.mkIf cfg.claudeModelDisplay (lib.mkAfter [ (commandHook "claude-hook") ])
    );
    programs.codex.hooks = lib.mkIf cfg.codexPreToolUse { PreToolUse = preToolUse "codex"; };
    xdg.configFile."opencode/plugins/keyveil.js" = lib.mkIf cfg.opencodeModelDisplay {
      source = "${opencodePlugins}/keyveil.js";
    };
    xdg.configFile."opencode/plugins/keyveil-pre-tool-use.js" = lib.mkIf cfg.opencodePreToolUse {
      source = "${opencodePlugins}/keyveil-pre-tool-use.js";
    };
    home.packages = [ cfg.package ];
    home.sessionPath = [ "${config.xdg.dataHome}/keyveil/current/bin" ];
    home.activation.keyveilPlugins = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
      if [[ -f "${config.xdg.configHome}/keyveil/config.toml" || -f "${config.xdg.dataHome}/keyveil/current/links.json" ]]; then
        run env XDG_CONFIG_HOME=${lib.escapeShellArg config.xdg.configHome} XDG_DATA_HOME=${lib.escapeShellArg config.xdg.dataHome} \
          ${cfg.package}/bin/keyveil plugins apply
      fi
    '';
    systemd.user.services = {
      keyveil-keyring = lib.mkIf cfg.gnomeKeyring (
        agent "GNOME Keyring system prompter" {
          Type = "dbus";
          BusName = "org.gnome.keyring.SystemPrompter";
          ExecStart = lib.getExe' cfg.package "keyveil-keyring";
        }
      );
      keyveil-polkit-agent = lib.mkIf cfg.polkitAgent (
        agent "polkit authentication agent" {
          ExecStart = lib.getExe' cfg.package "keyveil-polkit-agent";
        }
      );
      keyveil-systemd-agent-system = lib.mkIf cfg.systemdPasswordAgentSystemWide (
        agent "systemd authentication agent" {
          ExecStart = "${lib.getExe' cfg.package "keyveil-systemd-agent"} --system";
        }
      );
    };
    programs.git = lib.mkIf (cfg.gitSigning.openpgp || cfg.gitSigning.ssh || cfg.gitAskpass) {
      enable = true;
      includes = lib.mkAfter (
        lib.optional cfg.gitAskpass {
          contents.url."keyveil::https://".insteadOf = "https://";
        }
        ++ lib.optional cfg.gitSigning.openpgp {
          contents.gpg.openpgp.program = lib.getExe' cfg.package "keyveil-gpg";
        }
        ++ lib.optional cfg.gitSigning.ssh {
          contents.gpg.ssh.program = lib.getExe' cfg.package "keyveil-ssh-keygen";
        }
      );
    };
    programs.gpg.enable = lib.mkIf (cfg.gitSigning.openpgp || cfg.pinentry) true;
    programs.bash.initExtra = sudoAliasInit;
    programs.zsh.initContent = sudoAliasInit;
    programs.fish.interactiveShellInit = lib.mkIf enableSudoAlias (
      lib.mkAfter ''
        if status is-interactive; and test -n "$WAYLAND_DISPLAY"
          and test -z "$SSH_CONNECTION$SSH_CLIENT$SSH_TTY"
          and test "$SUDO_ASKPASS" = ${lib.escapeShellArg sudoAskpass}
          and test -x "$SUDO_ASKPASS"
          and not functions -q sudo
          alias sudo 'sudo -A'
        end
      ''
    );
    home.shellAliases = lib.mkIf cfg.sshAskpass (
      {
        ssh-add = lib.mkDefault (lib.getExe' cfg.package "keyveil-ssh-add");
      }
      // lib.optionalAttrs (!(cfg.settings.plugins.ssh.enable or false)) {
        ssh = lib.mkDefault (lib.getExe' cfg.package "keyveil-ssh");
      }
    );
    home.sessionVariables = {
      SUDO_ASKPASS = lib.mkIf cfg.sudoAskpass sudoAskpass;
    };
    xdg.configFile = {
      "keyveil/config.toml" = lib.mkIf (cfg.settings != { }) {
        source = settingsFormat.generate "keyveil-config.toml" cfg.settings;
      };
      "systemd/user/keyveild.service".source = "${cfg.package}/lib/systemd/user/keyveild.service";
      "systemd/user/graphical-session.target.wants/keyveild.service".source =
        "${cfg.package}/lib/systemd/user/keyveild.service";
    };
  };
}
