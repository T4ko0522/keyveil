# Hyprland

[セッション共通の準備](common.md)に沿って、既存の起動方法と `hyprctl version` を確認してください。現行版は [systemd のセッション連携](https://wiki.hypr.land/configuring/extra/systemd/)を内蔵しています。`graphical-session.target` が連動していれば手動の target や起動処理は追加しません。[UWSM](https://wiki.hypr.land/useful-utilities/uwsm/) を使用中なら既存の管理方法を維持します。

新しく TTY から起動する場合は、[公式の起動手順](https://wiki.hypr.land/getting-started/master-tutorial/)に従い、対象ユーザーで `start-hyprland` を使います。

[認可サービス](common.md#認可サービスを使う場合)を使う場合は、Hyprland 本体の実行ファイルと所属先を [NixOS](../distribution/nixos.md#ユーザー起動のコンポジター) または [AppImage](../distribution/appimage.md#ユーザー起動のコンポジター) で明示します。`start-hyprland` は起動用のため、照合先に指定しません。

[固有の IPC](common.md#コンポジター固有の-ipc任意) を使う場合は、`HYPRLAND_INSTANCE_SIGNATURE` が対象のインスタンスを示し、`hyprctl monitors` で有効な出力を取得できることを確認してください。

## Keyveil 導入後

フォーカスキーを追加する場合は、空いているキーを選びます。次は [Lua のキーバインド](https://wiki.hypr.land/configuring/core/binds/)（`hyprland.lua`）の例です。既存の `hyprland.conf` に Lua のコードを追記しないでください。

```lua
hl.bind("SUPER + SHIFT + K", hl.dsp.exec_cmd("keyveil focus"))
```

`Hyprland --verify-config --config ファイル名` で対象の設定を検証します。反映後は `hyprctl configerrors` と[共通の診断・フォーカス確認](common.md#導入後の自動起動とフォーカス)で結果を確認してください。Keyveil は layer shell を使うため、通常のウィンドウ用ルールを追加する前に既定動作を確認します。
