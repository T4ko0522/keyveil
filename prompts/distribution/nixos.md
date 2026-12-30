# NixOS のフル構成

本体と `keyveild.service` は対象ユーザーの Home Manager で管理します。AI Sudo、通常の sudo のパスワード入力、OpenPGP、SSH、Git HTTPS には別途 [NixOS の認可サービス](#認可サービスの設定)が必要です。両モジュールで同じリビジョンを使ってください。

[同梱プラグインを絞る](../../plugin/README.md#nix-で同梱するプラグインを選ぶ)場合は、両モジュールの `services.keyveil.package` に同じパッケージを指定してください。

使わない連携や前提が揃わない連携も設定に残し、明示的に `false` にします。既存設定は管理元で統合し、組み込み構成でも本体の起動確認、システム設定、ユーザー側の連携の順に進めます。

## Keyveil を使わない事前準備

既存の Home Manager の管理方法を確認してください。Flake で管理している場合、単独構成ではユーザーの Flake を、NixOS 組み込み構成ではシステムの Flake を使います。既存の `home.stateVersion` は維持してください。

この手順は Flake を使用します。既存の Home Manager が Flake を使っていない場合は、既存の設定を引き継ぐ移行案を提示し、承認後に移行してください。同じユーザーを単独構成と NixOS 組み込み構成で二重に管理しないでください。

Home Manager が未導入なら、[公式の単独構成例](https://nix-community.github.io/home-manager/nix-flakes/standalone.html)に従い、利用中の NixOS リリースに対応する nixpkgs と Home Manager でユーザーの Flake を用意してください。Flakes が無効なら、変更案の承認後に[Flakes を有効化](https://wiki.nixos.org/wiki/Flakes#Enabling_flakes_permanently)してください。

導入対象の機能に必要な Git、GnuPG、OpenSSH、sudo の既存設定を調べてください。デスクトップの agent と鍵は専用サービスに引き継がれません。鍵の作成や移動、sudoers と PAM の変更はこの手順では行いません。

既存の構成評価と適用方法を使い、ユーザーの Home Manager activation、systemd ユーザーマネージャー、D-Bus、logind の利用可否を確認してください。この事前準備は Keyveil の配布状況とは独立して実施できます。

## Keyveil の導入

Home Manager を管理する Flake に次の入力を追加してください。

```nix
inputs.keyveil.url = "github:T4ko0522/keyveil";
```

導入するリビジョンに対象アーキテクチャの `packages.<system>.default` と `homeManagerModules.default` があることを確認してください。不足していれば、完了した事前準備と残りの作業を報告してください。

Flake の `outputs` で入力全体を `inputs` として受け取ります（例：`outputs = inputs@{ nixpkgs, home-manager, ... }:`）。既存のモジュールを残し、構成に応じて次のどちらかを適用してください。

### Home Manager 単独構成

対象ユーザーの `homeManagerConfiguration` の `modules` に Keyveil を追加します。

```nix
modules = [ ./home.nix inputs.keyveil.homeManagerModules.default ];
```

### NixOS 組み込み構成

システムの Flake で `nixpkgs.lib.nixosSystem` の `modules` にある対象ユーザーの設定に、Keyveil を追加します。`alice` とファイルのパスは実環境に合わせてください。既に読み込んでいるモジュールは重複させません。

```nix
modules = [
  ./configuration.nix
  inputs.home-manager.nixosModules.home-manager
  {
    home-manager.users.alice.imports = [
      ./home.nix
      inputs.keyveil.homeManagerModules.default
    ];
  }
];
```

<details>
<summary>バイナリキャッシュを使う場合（任意）</summary>

`x86_64-linux` の標準パッケージは、ビルド結果がキャッシュにあればダウンロードできます。`nix.t4ko.pet` の署名鍵を信頼する場合は、Keyveil の初回ビルド前に次の設定を NixOS のシステム構成に追加して反映してください。この鍵の信頼は Keyveil 以外のパッケージにも及びます。

```nix
{
  nix.settings = {
    extra-substituters = [ "https://nix.t4ko.pet" ];
    extra-trusted-public-keys = [
      "nix.t4ko.pet-1:0eRO18L1/5diWYWboKKPTejQGhGCHNITwELiUaX7Kps="
    ];
  };
}
```

</details>

### 本体の有効化と確認

どちらの構成でも、対象ユーザーの Home Manager 設定（通常は `home.nix`）で本体を有効にしてください。

```nix
{
  services.keyveil.enable = true;
}
```

単独構成では `home-manager switch`、組み込み構成では `sudo nixos-rebuild switch` など、既存の方法で構成を評価・適用してください。[セッション共通の準備](../compositor/common.md)を確認し、Wayland セッションで `systemctl --user is-active keyveild.service` が `active` を返すことと、`keyveil doctor` で表示環境を確認してください。unit を手動で重複登録しないでください。

## 認可サービスの設定

対象は固定 UID を持つ 1 ユーザーの、有効かつ未ロックのローカル Wayland セッションです。管理者がコンポジターとその実行環境を信頼できる場合に限り有効にします。ユーザーが変更できる unit の内容や起動環境の完全性は検証しません。

既存の認証先を維持したまま、利用する経路のシステム側ブローカーを先に有効化して適用します。[表示先と logind セッションの条件](../compositor/common.md#認可サービスを使う場合)を確認してから、対応する Home Manager の連携を有効にしてください。導入を見送る場合は両方を無効にします。例えば AI Sudo では `sudoBroker.enable`、`settings.plugins.nh.enable`、`codexSwitch` を `false` にします。

NixOS のシステム構成も Flake で管理していることを確認してください。非 Flake 構成では、この例をそのまま適用できません。既存の認証先を維持し、移行する場合は先に変更案の承認を得てください。

- 組み込み構成では、本体と同じ `inputs.keyveil` を使います。
- 単独構成でシステムの Flake が別の場合は、システム側にも `inputs.keyveil` を追加し、`outputs` で `inputs` を受け取ります。ユーザー側の `flake.lock` で Keyveil の `locked.rev` を確認し、次の `<rev>` をそのコミット ID に置き換えてください。更新時も両方のリビジョンを揃えてください。

```nix
inputs.keyveil.url = "github:T4ko0522/keyveil/<rev>";
```

`nixpkgs.lib.nixosSystem` の `modules` に `inputs.keyveil.nixosModules.default` を追加します。次は標準の Niri または Sway を自動検出して 5 経路を使う場合のシステム側の例です。ユーザー名と登録先を実環境に合わせてください。使わない経路は `enable = false;` を明記します。通常の `sudo -A` だけを使う場合は `services.keyveil.enable` と `credentialBroker.sudo.enable` を `true` にし、`sudoBroker`、`openpgp`、`ssh`、`git` の各 `enable` を `false` にします。

```nix
{
  services.keyveil = {
    enable = true;
    sudoBroker = {
      enable = true;
      user = "alice";
    };
    credentialBroker = {
      user = "alice";
      sudo.enable = true;
      openpgp = {
        enable = true;
        pcsc.enable = false;
        publicKeys = [ ];
      };
      ssh = {
        enable = true;
        keys = [ "main" ];
        destinations.work = {
          host = "ssh.example.org";
          user = "alice";
          identity = "main";
        };
      };
      git = {
        enable = true;
        repositories = [ "https://git.example.org/team/project.git" ];
      };
    };
  };
}
```

[OpenPGP](../../docs/phase-5-credentials/credentials.md#認証元との接続) と [SSH](../../docs/phase-5-credentials/credentials.md#ssh-の応答先) の鍵は専用の保管先で管理し、秘密鍵を Nix ストアに含めないでください。Git HTTPS は[登録したリポジトリ](../../docs/phase-6-desktop/desktop.md#git-https-の認証先)だけが対象です。

### YubiKey で OpenPGP 署名する場合

PC/SC 経由でカードを使うには、NixOS の `services.pcscd.enable` と `security.polkit.enable` を有効にし、上の `openpgp` を次のように設定します。カードの署名鍵に対応する公開鍵ファイルを用意し、フィンガープリントを確認してください。

```nix
openpgp = {
  enable = true;
  pcsc.enable = true;
  publicKeys = [ ./signing-public.asc ];
};
```

`pcsc.enable` は専用の GPG エージェントにだけ `disable-ccid` と PC/SC のアクセス許可を設定します。利用者側で追加していた `scdaemon.conf` のマウントと同じ用途の Polkit ルールは外してください。

`publicKeys` は PC/SC と独立して使えます。例のような Nix のパス値か、パッケージの出力を参照するパスを指定します。ファイルの更新を追跡できない絶対パスの文字列は指定できません。ストアに入れるファイルには公開鍵だけを含めてください。

エージェントの起動時に `/var/lib/keyveil-gpg` の鍵リングへ追加・更新し、設定から外した鍵や手動で登録した鍵は削除しません。公開鍵の取り込み用に `keyveil-gpg-agent.service` に追加していた `ExecStartPost` は、`publicKeys` への移行時に外してください。Home Manager の `programs.gpg.publicKeys` はこの鍵リングには反映されません。

[Home Manager の連携設定](#home-manager-の連携設定)で `gitSigning.openpgp` を有効にします。OpenPGP で署名するリポジトリの `user.signingKey` に署名鍵のフィンガープリントを指定し、SSH 署名用の鍵設定は維持してください。

[仮想カードでの署名](../../docs/poc/p19-managed-agent/summary.md)を確認しました。実機の YubiKey はこの構成では未検証です。最初の署名時に Keyveil の PIN 入力を確認し、署名済みコミットを `git verify-commit HEAD` で検証してください。検証には利用者側の鍵リングにも公開鍵が必要です。

### ユーザー起動のコンポジター

標準の `niri-session` と Sway は通常の起動方法を維持できます。`programs.niri.enable` と `programs.sway.enable` の片方だけが有効なら、その実行ファイルと所属先を自動選択します。ソケット番号の指定やディレクトリの権限変更は不要です。

| 所属先 | 標準構成 | 要求時の条件 |
| --- | --- | --- |
| `session` | Sway | 接続相手が `seat0` の前景セッションの scope に所属 |
| `user-manager` | Niri | 対象ユーザーのサービスマネージャーに所属し、座席付きのログインが前景の 1 件だけ |

どちらも logind がユーザーの表示先に選んだセッションが前景であることを確認します。`user-manager` では接続相手がそのセッションに属することまでは確認できません。両方式とも、同じ UID ・実行ファイル・所属先の別インスタンスが唯一の候補なら区別できません。[信頼の範囲](../../docs/phase-8-security/security.md#起動照合)を確認してください。

両方を有効にする場合、標準の Sway ラッパーを確認できない場合、ほかのコンポジターを使う場合は、`services.keyveil.userCompositor` に実行中のバイナリの Nix ストアパス（`executable`）と上表の所属先（`placement`）を明示します。起動用のラッパーと実体を区別し、対象ユーザーのランタイムディレクトリにある `wayland-番号` の接続相手に合わせてください。

標準の Labwc を使う場合は、`pkgs` を受け取る NixOS モジュールで次のように指定します。[SDDM の隔離 VM](../../docs/poc/p18-sudo-display/implementation.md#sddm-でのユーザー起動) でこの指定と Niri ・ Sway の自動設定を確認しました。

```nix
programs.labwc.enable = true;
services.keyveil.userCompositor = {
  executable = "${pkgs.labwc}/bin/labwc";
  placement = "session";
};
```

認証先を切り替える前に、対象ユーザーの端末で次を実行します。

```sh
keyveil-display-connect --check
```

`ok` はその時点で表示先を一つに特定できたことを示します。ブローカーや認証先の動作は別途確認してください。

| 結果 | 確認すること |
| --- | --- |
| `socket-unavailable` / `ambiguous-display` | 実行ファイルが一致する `wayland-番号` が一つだけあるか。更新前の実行ファイルが動いていれば再ログインする |
| `connect-failed` | 候補の接続権限と待ち受け状態 |
| `discovery-limit` | ランタイムディレクトリの項目が 4096 件、または候補名が 32 件を超えていないか |
| `invalid-configuration` / `untrusted-executable` | NixOS の設定が適用済みで、実行ファイルが書き込み不可の Nix ストア内にあるか |
| `peer-executable` / `peer-pidfd` | ログインユーザーが接続相手の `/proc/<PID>/exe` を参照でき、カーネルが `SO_PEERPIDFD` に対応しているか |
| `placement-mismatch` | 接続相手が指定した `session` または `user-manager` に所属しているか |
| `ambiguous-session` | `user-manager` で同じユーザーの座席付きログインが複数ないか |
| `unit-unavailable` | 接続相手の生存と [systemd の GetUnitByPIDFD](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html) 対応（253 で追加） |
| `session-unavailable` | ロックやスリープの状態、`seat0` の前景と logind の表示先、システムバスへの接続 |
| `peer-credentials` / `peer-mismatch` / `peer-disconnected` | 接続相手の UID とプロセスの終了・再起動 |

### システムサービスのコンポジター

システムサービスで起動する場合は、利用する `sudoBroker` や `credentialBroker` に次の 2 項目を両方指定します。この場合、自動探索は行いません。

```nix
compositorUnit = "desktop-compositor.service";
waylandSocket = "/run/desktop-compositor/wayland-0";
```

コンポジターの起動時に、利用する専用ユーザーだけにソケットへの接続と親ディレクトリの通過を許可してください。AI Sudo は `keyveil-sudo`、通常の sudo は `keyveil-sudo-input`、ほかは `keyveil-gpg`、`keyveil-ssh`、`keyveil-git` です。

### システムのパスワード要求とタッチ通知

次の追加モジュールは、既に sudo で pam-u2f を使い、管理者が待機ファイルの指定を承認した場合の例です。既存の待機ファイルがあればその設定を優先し、Home Manager 側のパスも合わせます。PAM の認証方式や登録内容は変更しません。

```nix
{ lib, ... }:
let
  systemPasswords = true;
  manageWaitingFile = true;
  manageDetector = true;
  user = "alice";
  waitingFile = "/run/keyveil/pam-u2f-authpending";
in
{
  services.keyveil = {
    enable = true;
    systemdPasswordAgent.users = lib.optional systemPasswords user;
  };

  programs.yubikey-touch-detector = lib.mkIf manageDetector {
    enable = true;
    libnotify = false;
    unixSocket = true;
  };

  security.pam.u2f.settings.authpending_file = lib.mkIf manageWaitingFile waitingFile;
  systemd.tmpfiles.settings.keyveil = lib.mkIf manageWaitingFile {
    "${waitingFile}".f = { inherit user; mode = "0600"; };
  };
}
```

- [システムのパスワード要求](../../docs/phase-6-desktop/desktop.md#systemd-password-agent)に回答・取消できる権限を付与します。信頼する利用者の明示的な同意を得て、反映後に再ログインしてください。ユーザー向けの旧 `systemdPasswordAgent` は廃止済みです。
- [OpenPGP のタッチ検出](../authentication.md#openpgp-と-ssh-のタッチ待ち表示)は agent の通信に関わるため、同意を得て有効化します。検出器や待機ファイルを別途管理している場合は `manageDetector` や `manageWaitingFile` を `false` にして既存設定を維持します。カードを使わない場合は両方と、後述の `openpgp_detector`、`watchWaitingFile`、age ・ PKCS#11 の各 `enable` を `false` にします。

## Home Manager の連携設定

システム構成を再適用し、`keyveil integrations` で[有効にした認可先](../authentication.md#導入後の切り替え)が `socket` であることを確認します。ソケットの存在だけでは表示・認証を確認できません。上の例では常駐開始前に本人所有の待機ファイルを用意します。[待機ファイルの条件](../authentication.md#yubikey-のタッチ待ち表示)を満たせなければ `watchWaitingFile = false;` にします。

- `gitAskpass` は全 HTTPS URL を切り替え、未登録のリポジトリは使えなくなります。個別に切り替える場合は `gitAskpass = false;` とし、登録した URL にだけ `keyveil::` を付けます。
- `gitSigning.openpgp` と `gitSigning.ssh` は署名コマンドを個別に切り替えます。準備した方式だけを有効にしてください。署名形式、署名鍵、自動署名の設定は変わりません。以前の `gitSigning = true;` は下の例のように両方を `true` に置き換え、`gitSigning = false;` は削除してください。
- SSH プラグインで対話ログインを扱い、`sshAskpass` で `ssh-add` を管理します。SSH 連携を使わない場合は両方を `false` にします。プラグインだけを無効にすると `ssh` もエイリアスに変わります。[SSH の対象範囲](../../plugin/ssh/README.md)を確認してください。
- [sudo の別名](../../docs/phase-6-desktop/desktop.md#端末での-sudo)には利用中のシェルを Home Manager で管理する必要があります。Polkit は既存のエージェントと競合しないようにし、切り戻し用に元の設定を控えます。
- [GNOME Keyring](../../docs/phase-11-desktop-auth/desktop-auth.md#導入と復旧) の GCR 4 プロンプターを切り替える場合だけ `gnomeKeyring = true;` にします。既存のプロンプターと同時に登録できません。キーリングを保管するデーモンは停止しないでください。

```nix
{ lib, ... }:
let
  watchWaitingFile = true;
in
{
  services.keyveil = {
    enable = true;
    sudoAskpass = true;
    sudoAlias = true;
    pinentry = true;
    gitSigning.openpgp = true;
    gitSigning.ssh = true;
    gitAskpass = true;
    sshAskpass = true;
    polkitAgent = true;
    gnomeKeyring = false;
    systemdPasswordAgentSystemWide = true;
    settings = {
      agent_sudo.mcp = false;
      touch = {
        openpgp_detector = true;
        waiting_file = lib.mkIf watchWaitingFile "/run/keyveil/pam-u2f-authpending";
      };
      plugins = {
        ssh.enable = true;
        nh.enable = true;
        age.enable = true;
        pkcs11.enable = true;
      };
    };
  };
}
```

`graphical-session.target` と `keyveild.service` の後に各エージェントが起動します。以前の例で追加した `afterSession` と各エージェントへの指定は削除できます。

`systemPasswords` と `systemdPasswordAgentSystemWide` は同じ値にします。既存の `config.toml` があれば内容を `settings` に統合してから管理を移してください。[旧プラグイン設定](../../plugin/README.md#有効化と解除)の `plugins.*.package` は削除し、外部ラッパーが旧パッケージを直接参照していないか確認します。

[Niri のフォーカスキーと表示先モニター](../compositor/niri.md#keyveil-導入後)はこの例に含めていません。希望がある項目だけを追加します。

## AI エージェントと連携する

次は Home Manager で [OpenCode と Claude Code のモデル表示](../../docs/phase-4-agent-sudo/identity.md#claude-code)を設定し、Codex からローカルの [nh](../../plugin/nh/README.md) を呼ぶ例です。使わないアプリの `openCode`、`claudeModels`、`codexSwitch` は `false` にします。既存の Claude Code 設定を別の方法で管理している場合は、`claudeModels` と `services.keyveil.claudePreToolUse` を両方 `false` にし、[配布版のフック](../../integrations/claude/settings.json)を既存の各イベント配列に追記してください。

```nix
{ config, lib, pkgs, ... }:
let
  openCode = true;
  claudeModels = true;
  codexSwitch = true;
  package = config.services.keyveil.package;
  switch = pkgs.writeShellScriptBin "codex-keyveil-switch" ''
    if [ "$#" -ne 0 ]; then exit 2; fi
    exec ${package}/libexec/keyveil/plugins/nh/bin/nh os switch
  '';
in
{
  services.keyveil.installSkill = true;
  services.keyveil.claudePreToolUse = false;
  xdg.configFile."opencode/plugins/keyveil.js" = lib.mkIf openCode {
    source = "${package}/share/keyveil/integrations/opencode/keyveil.js";
  };
  programs.claude-code = lib.mkIf (claudeModels || config.services.keyveil.claudePreToolUse) {
    package = null; # 既に導入済みの Claude Code を使う
    enable = true;
    settings.hooks = lib.mkIf claudeModels (lib.genAttrs [ "SessionStart" "PostModelSwitch" "SessionEnd" ] (_: [
      { hooks = [ { type = "command"; command = "${lib.getExe package} claude-hook"; } ]; }
    ]));
  };
  home.packages = lib.optional (codexSwitch && (config.services.keyveil.settings.plugins.nh.enable or false)) switch;
}
```

`installSkill` は Keyveil のデータディレクトリに [AI Sudo の Skill](../../skills/keyveil-sudo/SKILL.md) を置きます。Codex の既存の承認ルールは維持し、切り替えを依頼されたときだけ引数なしの `codex-keyveil-switch` を使います。既存の専用ルールで旧ラッパーの絶対パスを指定している場合は、利用者の承認後に `lib.getExe' switch "codex-keyveil-switch"` の結果に更新してください。汎用の `nh` に許可を広げません。

モデル表示と[実行前フック](../../docs/phase-10-agent-integration/agents.md#連携のセットアップ)は個別に選べます。Claude Code の実行前フックを Home Manager で管理する場合は `programs.claude-code.mutableSettings = false;` と `services.keyveil.claudePreToolUse = true;` を指定します。フックを一括無効化している場合は有効にできません。

CLI で管理する場合は `keyveil agents install <対象>` で差分を確認し、承認後に `--apply` を付けて反映します。対象は `claude`、`codex`、`opencode`、`pi` です。宣言管理されたファイルを CLI で上書きしません。

[MCP](../../docs/phase-12-remote/remote.md#mcp-サーバー) を希望する場合だけ、AI Sudo の導入後に `services.keyveil.settings.agent_sudo.mcp = true;` を指定し、クライアントに `keyveil mcp` を stdio サーバーとして登録します。

## 動作確認

1. [管理方法に応じて再適用](#本体の有効化と確認)し、新しい端末で `keyveil config check`、`keyveil reload`、`keyveil doctor`、`keyveil integrations` の順に実行します。[sudo の入力とタッチ通知](../authentication.md#一般の-sudo-の設定と確認)と有効にした認証の成功・取消を確認します。
2. `keyveil-polkit-agent.service`、`keyveil-keyring.service`、`keyveil-systemd-agent-system.service` のうち、有効にしたサービスを 1 つずつ `systemctl --user is-active サービス名` で確認します。実際の要求への応答は利用者の立ち会いで確認します。
3. `keyveil plugins list` で有効にした項目が `active` であることと、`command -v` で `ssh`、`nh`、[age-plugin-yubikey](../../plugin/age/README.md)、[pkcs11-tool と yubico-piv-tool](../../plugin/pkcs11/README.md) の参照先を確認します。カード操作には既存の PC/SC と対応する鍵が必要です。確認だけのためにシステム切り替えや昇格は実行しません。
4. 対象の AI エージェントを再起動し、次回の通常利用時にモデル表示を確認します。実行前フックは `keyveil agents status` で確認し、Codex では利用者が `/hooks` で信頼設定を確認します。
5. 失敗した連携は [Home Manager から順に戻し](#元の構成に戻す)、既存エージェント、フック、待機ファイル設定を復元します。システム要求への応答権限を撤回したら既存セッションを終了します。

## 元の構成に戻す

進行中の処理を終了し、先に Home Manager の連携と手動設定を戻します。MCP の登録はクライアント側で外します。CLI で登録した実行前フックは `keyveil agents uninstall <対象>` で差分を確認してから `--apply` で解除します。手動で指定した Git の `keyveil::` 付き URL を元に戻し、端末やアプリを開き直してください。

NixOS の今回の設定を戻して再適用し、撤去した経路が `unavailable` になり、従来の認証手段が使えることを確認します。専用の鍵は自動削除されません。保管先の所有者とアクセス権を確認し、不要になった表示用のアクセス許可も取り消してください。
