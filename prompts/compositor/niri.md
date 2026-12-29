# Niri

[セッション共通の準備](common.md)に沿って、既存の起動方法を確認してください。[Niri の systemd 連携](https://niri-wm.github.io/niri/Example-systemd-Setup.html)を使う場合は、ディスプレイマネージャーの Niri セッション、またはログイン済み TTY から `niri-session` で起動します。NixOS の[認可サービス](../distribution/nixos.md#ユーザー起動のコンポジター)でも標準の `niri-session` を使えます。

[固有の IPC](common.md#コンポジター固有の-ipc任意) を使う場合は、`NIRI_SOCKET` が対象セッションのソケットを指し、`niri msg outputs` で有効な出力を取得できることを確認してください。環境変数の引き継ぎには既存のセッション連携を優先してください。

## Keyveil 導入後

フォーカスキーと表示先モニターは個別に任意です。希望がない項目は追加・変更しません。表示先を固定する場合だけ、`niri msg outputs` で確認した接続中の出力名を利用者に選んでもらいます。Home Manager では `services.keyveil.settings.overlay.output = "DP-1";` の出力名を置き換えて再適用します。手動管理では `config.toml` の `[overlay]` に `output` を指定します。`keyveil config check`、`keyveil reload` の順に実行し、`keyveil preview --overlay touch` で表示先を確認してください。[認可サービスの表示先](common.md#認可サービスを使う場合)は別に照合します。

[キーバインド](https://niri-wm.github.io/niri/Configuration:-Key-Bindings.html)を追加する場合は、使用中の `config.kdl` の `binds` に空いているキーを選んで統合します。FUSE を使わない AppImage でも `spawn` には各引数を個別に渡してください。

```kdl
binds {
    Mod+Shift+K { spawn "keyveil" "focus"; }
}
```

`niri validate` で検証します。別の設定ファイルを使う場合は `niri validate --config ファイル名` で起動時と同じファイルを指定してください。反映後は[共通の診断・フォーカス確認](common.md#導入後の自動起動とフォーカス)を実施してください。
