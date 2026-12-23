# Sway

[セッション共通の準備](common.md)を実施してください。ディスプレイマネージャーの Sway セッション、またはログイン済み TTY から `sway` で起動してください。既存の Home Manager やディストリビューションの設定に systemd 連携があるか先に確認してください。

連携がない場合は、[Sway の systemd 設定](https://github.com/swaywm/sway/wiki/Systemd-integration)に従って、承認後にユーザー unit の管理元で `sway-session.target` を定義してください。手動管理の場合は `~/.config/systemd/user/sway-session.target` に配置してください。

```ini
[Unit]
Description=Sway session
BindsTo=graphical-session.target
Wants=graphical-session-pre.target
After=graphical-session-pre.target
```

`systemctl --user daemon-reload` を実行し、Sway の設定元（手動管理なら `~/.config/sway/config`）に次の起動・終了処理を追加してください。環境の引き継ぎが終わってから target を開始する必要があるため、最初の行は 1 つの `exec` にまとめてください。

```text
exec "dbus-update-activation-environment --systemd XDG_RUNTIME_DIR XDG_SESSION_ID WAYLAND_DISPLAY XDG_CURRENT_DESKTOP SWAYSOCK && systemctl --user start sway-session.target"
exec "swaymsg -t subscribe '[\"shutdown\"]' && systemctl --user stop sway-session.target"
```

`SWAYSOCK` が対象セッションのソケットを指し、`swaymsg -t get_outputs` で有効な出力を取得できることを確認してください。設定変更後は再ログインして起動・終了処理を確認してください。

Keyveil 導入後、既存の設定に空いているキーを選んで追加してください。

```text
bindsym Mod4+Shift+k exec keyveil focus
```

`sway --validate --config ~/.config/sway/config` で設定を確認してください。導入後は `keyveil doctor` の `compositor.config` が `sway` であることと、[共通のフォーカス確認](common.md)を実施してください。
