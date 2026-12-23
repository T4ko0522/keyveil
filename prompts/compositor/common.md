# セッション共通の準備

Keyveil の配布物がなくても、この準備は進められます。既存のコンポジター、ディスプレイマネージャー、Home Manager、UWSM によるセッション管理を調べ、承認された不足分だけを補ってください。以下の設定パスは手動管理の場合の例です。Home Manager などが生成する設定や unit は生成元を変更し、既存の適用手順で反映してください。コンポジター自体が未導入なら、OS の公式パッケージと提供される Wayland セッションを使用してください。

対象セッション内で `systemctl --user is-system-running` と `busctl --user list` が応答し、`loginctl show-session "$XDG_SESSION_ID" -p Type -p Active -p LockedHint` が対象の Wayland セッションを示し、Active=yes、LockedHint=no であることを確認してください。`is-system-running` が `degraded` の場合は失敗している unit を確認してください。

同一ユーザーで複数の Wayland セッションがある場合は、共有されるユーザーマネージャーの環境を上書きしないでください。コンポジター別の起動方法を整えた後、現在のセッションの端末から、次の変数と該当する識別変数だけを明示してユーザーマネージャーと D-Bus に渡してください。既にセッション管理が行っている場合は追加不要です。

```sh
dbus-update-activation-environment --systemd XDG_RUNTIME_DIR XDG_SESSION_ID WAYLAND_DISPLAY XDG_CURRENT_DESKTOP
```

識別変数は Sway が `SWAYSOCK`、Niri が `NIRI_SOCKET`、Hyprland が `HYPRLAND_INSTANCE_SIGNATURE` です。同じコマンドの末尾に 1 つ追加してください。値が未設定ならログイン経路を調べ、実在する別のセッションの ID を流用しないでください。不要な識別変数がユーザーマネージャーに残っている場合は、他のセッションで使っていないことを確かめてから `systemctl --user unset-environment` で対象名だけを削除してください。環境変数の値は会話や作業記録に載せないでください。

再ログイン後も変数が引き継がれ、`graphical-session.target` がセッション中だけ有効になることを確認してください。

## 導入後の自動起動とフォーカス

配布版の `keyveild.service` を `graphical-session.target` から起動してください。Home Manager で管理する場合はその設定を使い、コンポジターの起動設定からデーモンを重複起動しないでください。

キーバインドの例にある `keyveil` は対象セッションから解決できる CLI です。AppImage 版では配布版が指定する CLI の呼び出し方に置き換えてください。既存の割り当てと競合しないキーを利用者と選んでください。`keyveil focus` は表示中の要求に明示的な入力フォーカスを求めます。入力後はパネルを閉じるか折りたたんで背面へ戻せることを確認してください。通常表示やホバーだけで背面の入力が奪われないことも確認してください。
