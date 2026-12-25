# デスクトップ統合

- [x] Git HTTPS と一般の sudo の AskPass を個別に有効化する。
- [x] [Polkit と systemd Password Agent の PoC](../poc/p16-desktop-agents/summary.md) で実 Authority の権限とシステム全体の要求への応答を確認する。
- [x] Git ・ sudo AskPass で取消、期限、切断、画面ロック、復旧を隔離検証する。

## 状態連携と操作支援

- [x] [常駐処理](../phase-3-daemon/daemon.md) の公開状態をセッション D-Bus に接続する。Waybar と Quickshell で初回表示、状態変化、再接続を試す。購読経路で要求を操作できず、コマンドや入力値が流れないことを確認する。
- [x] Niri ・ Hyprland のキーバインドから [表示中の要求](../phase-2-overlay/overlay.md) を呼び出す。要求がないときやロック中に入力欄を開かないことを確認する。
- [x] 効果音、デスクトップ通知、読み上げに対応する。待機リマインダー・抜き忘れ通知の個別設定を確認する。通知や読み上げに入力内容、コマンド、パスが含まれないことを検証する。
- [x] 表示環境と認証経路の[読み取り専用診断](#診断)を追加する。

## 完了条件

仕様の段階 3 を満たし、既存エージェントに戻せる。状態購読や通知を停止しても認証処理が継続する。

## Home Manager の個別設定

`services.keyveil.enable` だけを有効にすると、パッケージと常駐サービスを導入する。以前の自動連携を引き続き使う場合は、必要な項目を明示的に有効にする。各項目は既定で無効。

| `services.keyveil` の項目 | 有効にしたときの変更 |
| --- | --- |
| `gitSigning` | Git と GnuPG を有効化し、OpenPGP 用に `keyveil-gpg`、SSH 用に `keyveil-ssh-keygen` を指定する。自動署名は設定しない |
| `pinentry` | GnuPG と gpg-agent を有効化し、Pinentry を `keyveil-pinentry` に変更する |
| `sshAskpass` | SSH の AskPass を指定し、利用を優先する |
| `gitAskpass` | Git HTTPS 用に `GIT_ASKPASS` を設定する |
| `sudoAskpass` | 一般の `sudo -A` 用に `SUDO_ASKPASS` を設定する。AI Sudo は対象外 |
| `polkitAgent` | グラフィカルセッションで `keyveil-polkit-agent` を起動する。既存のエージェントと登録が競合すると起動に失敗する |
| `systemdPasswordAgent` | `keyveil-systemd-agent --user` を起動し、同じユーザーの systemd パスワード要求に応答する |
| `systemdPasswordAgentSystemWide` | `keyveil-systemd-agent --system` を起動し、管理者が許可したユーザーからシステム全体の要求に応答する |
| `installSkill` | Keyveil のデータディレクトリに AI Sudo の Skill を配置する |
| `plugins.ssh.enable` | [対話ログイン用の ssh](../../plugin/ssh/README.md) を優先し、入力から接続完了まで表示する |
| `plugins.age.enable` | [age と agenix の YubiKey 復号](../../plugin/age/README.md) で PIN 入力とタッチ待ちを表示する |

Polkit にはローカルのアクティブなセッションを示す `XDG_SESSION_ID` と libpolkit-agent が必要。認証候補が複数ある場合は表示された UID から 1 つを入力する。既存エージェントの停止や復元は自動で行わない。

### config.toml

`services.keyveil.enable = true;` のとき、Home Manager は `services.keyveil.settings` を統合して `$XDG_CONFIG_HOME/keyveil/config.toml` を生成する。既存のファイル管理を続ける場合は `settings` を省略するか `{ }` にする。

```nix
services.keyveil.settings = {
  overlay.output = "DP-1";
  touch.openpgp_detector = true;
};
```

表示先の `overlay` と [OpenPGP のタッチ待機](../phase-3-daemon/daemon.md#openpgp-のタッチ待機)の `touch` は別々のモジュールに書ける。適用後は `keyveil config check` で設定を検証できる。

### systemd Password Agent

ユーザー向けは `$XDG_RUNTIME_DIR/systemd/ask-password`、システム向けは `/run/systemd/ask-password` を監視する。両方を有効化できる。要求と応答先の所有者、要求元の生存を確認するが、同じ UID のアプリ同士は識別できない。見出しで対象を確認し、心当たりのない要求には入力しない。

入力は既定でマスクし、`Echo=yes` なら表示する。`Silent=yes` が優先され、入力文字数や表示ボタンも出さない。Keyveil は応答をキャッシュしない。

システム向けを使うには、NixOS 側で `inputs.keyveil.nixosModules.default` を読み込み、`services.keyveil.enable = true;` と `services.keyveil.systemdPasswordAgent.users = [ "alice" ];` を設定する。`alice` を信頼するユーザー名に置き換え、適用後に再ログインする。Home Manager 側で `services.keyveil.systemdPasswordAgentSystemWide = true;` を設定する。

`keyveil-password` グループに所属するプロセスは、画面を経由せずに任意のシステム要求に回答・取消できる。権限を与える相手を限定する。応答時は systemd が接続ごとに root で `keyveil-systemd-agent --reply` を起動し、root 所有の要求と応答先を再確認する。ログイン前や起動時のディスク解除は対象外。

既存エージェントと併用すると最初の応答が採用される。元に戻すには該当する Home Manager の設定を無効化する。システム向けの許可を撤回するときは、進行中の応答を終了し、NixOS 側のユーザー一覧から外して既存のログインセッションを終了する。空の一覧では応答用ソケットを設置しない。

## Home Manager を使わない場合

Cargo で導入する場合は、リポジトリのルートから同じインストール先に配置する。[表示環境とホスト側の前提](../phase-7-compatibility/compatibility.md#機能ごとに残る依存)も確認する。

```sh
cargo install --locked --path crates/cli --bin keyveil
cargo install --locked --path crates/daemon --bin keyveild
cargo install --locked --path crates/credentials --bins
```

次のコマンドは CLI と同じディレクトリにある実行ファイルを絶対パスで指定し、設定を標準出力に書く。ファイルの変更やサービスの起動は行わない。

- `keyveil export systemd` の出力先はユーザーの systemd 設定ディレクトリにある `keyveild.service`。既定は `~/.config/systemd/user/keyveild.service`。セッション情報をユーザーサービスに渡せることを確認し、配置後に `systemctl --user daemon-reload` と `systemctl --user enable --now keyveild.service` で有効化する。
- `keyveil export git-signing` の出力を Git のユーザー設定に取り込むと、OpenPGP と SSH の署名プログラムを指定できる。自動署名、署名形式、Pinentry は変更しない。既存の一時サービスやリポジトリ固有の指定がある場合は[移行判断](../adr/0002-host-integration.md)を先に確認する。

## 診断

`keyveil integrations` は実行した作業ツリーの Git 署名設定、gpg-agent.conf の Pinentry 指定、AskPass の指定を調べる。Git が入力を求める際の候補は [Git の優先順](https://git-scm.com/docs/gitcredentials) に従い、`GIT_ASKPASS`、`core.askPass`、`SSH_ASKPASS` の順で判定する。`configured` は実行可能なファイルの名前が Keyveil と一致、`other` は別の経路、`unset` は指定なし、`unavailable` は指定先が利用不能、`unknown` は判定不能を示す。SSH で AskPass が禁止されている場合や Git の指定が空の場合は `disabled` になる。稼働中のエージェントへの反映や認証の成功は確認しない。

`git.signing.scope` は有効な OpenPGP プログラムの設定元を示す。例えば `local` はリポジトリ、`global` はユーザー設定。別の署名形式が選ばれていれば、その形式の設定元を示す。

`keyveil doctor` はこれに常駐処理、セッション、表示環境、システムコマンド、USB、タッチ待機ファイル、sudo の PAM 構成を加える。`pam.u2f` は sudo の auth 設定と参照先にあるモジュール名、`yubico.usb` はベンダー ID の有無を示す。指定したフォントを読めない場合や空の場合は `fonts` が `unavailable` になる。それ以外で未指定のフォントがあれば `system` とし、代替フォントの有無までは判定しない。登録情報を読まず、認証を試行しない。

`compositor.config` は環境から判定した接続先の種類を示す。複数指定は `ambiguous`、不正な指定は `invalid`、未指定は `unset`。これらの場合、出力と配列の取得にコンポジター固有の IPC を使わない。実際の接続可否はこの項目では判定しない。

両方とも `--json` で項目名と状態の一覧を返す。`doctor` は設定、指定されたフォント、デーモン、logind のセッション、Wayland の layer shell のどれかが利用できない場合に終了コード 1 を返す。その他の項目は参考情報で、`integrations` は未設定でも 0 を返す。不正な引数はどちらも 2。

## セッション D-Bus

`keyveild` はバス名とインターフェース名 `org.keyveil.Status1`、オブジェクト `/org/keyveil/Status1` の読み取り専用プロパティ `Snapshot` に [CLI と同じ JSON](../phase-3-daemon/daemon.md#状態購読と設定) を返す。`PropertiesChanged` を購読し、初回とサービスの所有者が変わったときに現在値を読み直す。要求の操作はできない。

## Waybar と Quickshell

[Waybar のモジュール](../../integrations/waybar/config.json) と [Quickshell のパネル](../../integrations/quickshell/shell.qml) は PATH にある `keyveil status --watch` を使う。CLI が終了したら 1 秒後に再接続する。

隔離 Sway での確認には `poc/target/debug/notifications --bars` に順に Keyveil CLI、sway-unwrapped の sway、waybar、qs、grim、dbus-daemon の実行ファイルを指定する。模擬ソケットで初回と再接続時の購読要求を確認し、待機中から要求中への画面変化と再接続後の待機表示を比較する。

## AskPass の隔離検証

[P10 の隔離手順](../poc/p10-secret-input/implementation.md) で対象を `keyveil-git-askpass` と `keyveil-sudo-askpass` に替え、各バイナリを直接起動した。

- `--askpass --clipboard` で入力、折りたたみ、模擬 logind のロックによる破棄と次の要求への応答を確認した。
- `--askpass --clipboard --lifecycle` で入力後の Esc と 120 秒の期限切れを確認した。どちらも終了コード 1 で標準出力は空、次の要求では新しい入力だけを返した。
- `keyveil-credentials` の `response_disconnect` で表示待ち中の応答先切断を確認した。
