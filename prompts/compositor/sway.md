# Sway

[セッション共通の準備](common.md)に沿って、既存の起動方法と systemd 連携を確認してください。新規に起動する場合はディスプレイマネージャーの Sway セッション、またはログイン済み TTY で `sway` を使います。

[NixOS の自動設定](../distribution/nixos.md#ユーザー起動のコンポジター)では、標準の Sway が前景のログインセッションに属することを確認します（`placement` は `session`）。ユーザーサービスで起動する構成では `placement` に `user-manager` を指定します。[AppImage の設定例](../distribution/appimage.md#ユーザー起動のコンポジター)も実際の起動方法に合わせてください。

[固有の IPC](common.md#コンポジター固有の-ipc任意) を使う場合は、`SWAYSOCK` が対象のソケットを指し、`swaymsg -t get_outputs` で有効な出力を取得できることを確認します。

## systemd 連携がない場合

既に `graphical-session.target` がセッションに連動する場合は、この設定を追加しません。連携がなければ、承認後に [Sway の systemd 設定](https://github.com/swaywm/sway/wiki/Systemd-integration)に従い、ユーザー unit の管理元で `sway-session.target` を定義します。手動管理での配置例は `~/.config/systemd/user/sway-session.target` です。

```ini
[Unit]
Description=Sway session
BindsTo=graphical-session.target
Wants=graphical-session-pre.target
After=graphical-session-pre.target
```

`systemctl --user daemon-reload` を実行し、Sway の設定元に次の処理を追加してください。環境の引き継ぎと target の開始は順序を保つため 1 つの `exec` で実行します。固有の IPC を使わない場合は引き継ぎ対象から `SWAYSOCK` を除きます。

```text
exec "dbus-update-activation-environment --systemd XDG_RUNTIME_DIR XDG_SESSION_ID WAYLAND_DISPLAY SWAYSOCK && systemctl --user start sway-session.target"
exec swaymsg -t subscribe '["shutdown"]' && systemctl --user stop sway-session.target
```

`sway --validate --config ~/.config/sway/config` のパスを実際の設定ファイルに合わせて検証し、再ログインして起動・終了処理を確認します。

## Keyveil 導入後

キーバインドを追加する場合は、空いているキーを選んでください。

```text
bindsym Mod4+Shift+k exec keyveil focus
```

設定を再検証して反映し、[共通の診断・フォーカス確認](common.md#導入後の自動起動とフォーカス)を実施してください。
