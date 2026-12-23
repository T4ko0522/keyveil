# Niri

[セッション共通の準備](common.md)を実施してください。ディスプレイマネージャーの Niri セッション、またはログイン済み TTY から `niri-session` で起動すると systemd と連携します。現在の構成が直接 `niri` を起動している場合は、承認後に起動方法を変更してください。[Niri の systemd 設定](https://github.com/niri-wm/niri/blob/main/docs/wiki/Example-systemd-Setup.md)

`NIRI_SOCKET` が対象セッションのソケットを指し、`niri msg outputs` で有効な出力を取得できることを確認してください。環境変数の引き継ぎは Niri のセッション連携を優先し、独自の起動処理を追加する前に再ログインして確認してください。

Keyveil 導入後、設定の管理元で `config.kdl` の `binds` ブロックへ、空いているキーに合わせて統合してください。[Niri のキーバインド](https://github.com/niri-wm/niri/blob/main/docs/wiki/Configuration%3A-Key-Bindings.md)

```kdl
binds {
    Mod+Shift+K { spawn "keyveil" "focus"; }
}
```

`niri validate` で設定を確認してください。導入後は `keyveil doctor` の `compositor.config` が `niri` であることと、[共通のフォーカス確認](common.md)を実施してください。
