{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.keyveil;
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
  agent = name: args: {
    Unit = {
      Description = "Keyveil ${name} authentication agent";
      PartOf = [ "graphical-session.target" ];
      After = [ "keyveild.service" ];
      Requires = [ "keyveild.service" ];
    };
    Service = {
      ExecStart = (lib.getExe' cfg.package "keyveil-${name}-agent") + args;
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
    gitSigning = lib.mkEnableOption "Keyveil for Git signing";
    pinentry = lib.mkEnableOption "GnuPG clients for Keyveil managed Pinentry";
    sshAskpass = lib.mkEnableOption "managed SSH and ssh-add aliases (requires the system credential broker)";
    claudePreToolUse = lib.mkEnableOption "Keyveil PreToolUse for Claude Code";
    installSkill = lib.mkEnableOption "Keyveil Agent Skill";
    gitAskpass = lib.mkEnableOption "managed Git HTTPS for registered repositories (requires the system credential broker)";
    sudoAskpass = lib.mkEnableOption "Keyveil AskPass for sudo -A";
    sudoAlias = lib.mkEnableOption "a local interactive Wayland sudo -A alias with Keyveil sudoAskpass";
    polkitAgent = lib.mkEnableOption "Keyveil Polkit authentication agent";
    gnomeKeyring = lib.mkEnableOption "Keyveil GNOME Keyring system prompter (GCR 4)";
    systemdPasswordAgentSystemWide = lib.mkEnableOption "Keyveil for system-wide systemd password requests";
    plugins.ssh = {
      enable = lib.mkEnableOption "Keyveil wrapper for the ssh command";
      package = lib.mkOption {
        type = lib.types.package;
        description = "Keyveil SSH plugin package providing ssh";
      };
    };
    plugins.nh = {
      enable = lib.mkEnableOption "Keyveil plugin for local nh os switch";
      package = lib.mkOption {
        type = lib.types.package;
        description = "Keyveil nh plugin package with the supported nh executable";
      };
    };
    plugins.age = {
      enable = lib.mkEnableOption "Keyveil plugin for age-plugin-yubikey and agenix";
      package = lib.mkOption {
        type = lib.types.package;
        description = "Keyveil age plugin package providing age-plugin-yubikey";
      };
    };
    plugins.pkcs11 = {
      enable = lib.mkEnableOption "Keyveil plugin for PIV and PKCS#11 tools";
      package = lib.mkOption {
        type = lib.types.package;
        description = "Keyveil plugin package providing yubico-piv-tool and pkcs11-tool";
      };
    };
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
        assertion = !cfg.claudePreToolUse || config.programs.claude-code.enable;
        message = "services.keyveil.claudePreToolUse requires programs.claude-code.enable.";
      }
      {
        assertion = !cfg.claudePreToolUse || !config.programs.claude-code.mutableSettings;
        message = "services.keyveil.claudePreToolUse requires immutable Claude Code settings so disabling it removes the hook.";
      }
      {
        assertion =
          !cfg.claudePreToolUse || !(config.programs.claude-code.settings.disableAllHooks or false);
        message = "services.keyveil.claudePreToolUse requires Claude Code hooks to remain enabled.";
      }
    ];
    programs.claude-code.settings.hooks.PreToolUse = lib.mkIf cfg.claudePreToolUse (
      lib.mkAfter [
        {
          matcher = "Bash";
          hooks = [
            {
              type = "command";
              command = "${lib.getExe' cfg.package "keyveil"} pre-tool-use claude";
            }
          ];
        }
      ]
    );
    home.packages = [
      cfg.package
    ]
    ++ lib.optional cfg.plugins.ssh.enable (lib.hiPrio cfg.plugins.ssh.package)
    ++ lib.optional cfg.plugins.nh.enable (lib.hiPrio cfg.plugins.nh.package)
    ++ lib.optional cfg.plugins.age.enable (lib.hiPrio cfg.plugins.age.package)
    ++ lib.optional cfg.plugins.pkcs11.enable (lib.hiPrio cfg.plugins.pkcs11.package);
    systemd.user.services = {
      keyveil-keyring = lib.mkIf cfg.gnomeKeyring {
        Unit = {
          Description = "Keyveil GNOME Keyring system prompter";
          PartOf = [ "graphical-session.target" ];
          After = [ "keyveild.service" ];
          Requires = [ "keyveild.service" ];
        };
        Service = {
          Type = "dbus";
          BusName = "org.gnome.keyring.SystemPrompter";
          ExecStart = lib.getExe' cfg.package "keyveil-keyring";
          UMask = "0077";
        };
        Install.WantedBy = [ "graphical-session.target" ];
      };
      keyveil-polkit-agent = lib.mkIf cfg.polkitAgent (agent "polkit" "");
      keyveil-systemd-agent-system = lib.mkIf cfg.systemdPasswordAgentSystemWide (
        agent "systemd" " --system"
      );
    };
    programs.git = lib.mkIf (cfg.gitSigning || cfg.gitAskpass) {
      enable = true;
      includes = lib.mkAfter (
        lib.optional cfg.gitAskpass {
          contents.url."keyveil::https://".insteadOf = "https://";
        }
        ++ lib.optional cfg.gitSigning {
          contents.gpg = {
            openpgp.program = lib.getExe' cfg.package "keyveil-gpg";
            ssh.program = lib.getExe' cfg.package "keyveil-ssh-keygen";
          };
        }
      );
    };
    programs.gpg.enable = lib.mkIf (cfg.gitSigning || cfg.pinentry) true;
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
      // lib.optionalAttrs (!cfg.plugins.ssh.enable) {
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
