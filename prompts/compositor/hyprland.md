# Hyprland

[セッション共通の準備](common.md)を実施してください。既に UWSM または Home Manager でセッションを管理していれば、その起動方法を維持してください。systemd 連携がない場合は、OS が提供する UWSM を導入し、ディスプレイマネージャーの UWSM 対応 Hyprland セッション、またはログイン済み TTY から `uwsm start hyprland.desktop` で起動する構成を提案してください。デスクトップファイル名はインストールされたものを確認してください。[Hyprland の systemd 起動](https://wiki.hypr.land/0.51.0/Useful-Utilities/Systemd-start/)

`HYPRLAND_INSTANCE_SIGNATURE` が対象のインスタンスを示し、`hyprctl monitors` で有効な出力を取得できることを確認してください。UWSM の環境引き継ぎを確認し、不足する場合は共通手順で識別変数も渡してください。

Keyveil 導入後、使用中のバージョンと設定形式を確認してください。以下は `hyprland.conf` 形式の例です。空いているキーを選び、設定の管理元に反映してください。[Hyprland のキーバインド](https://wiki.hypr.land/0.51.0/Configuring/Binds/)

```ini
bind = SUPER SHIFT, K, exec, keyveil focus
```

`hyprctl reload` の結果を確認してください。Keyveil は layer-shell を使うため、通常のウィンドウに対するフォーカスルールを追加する前に既定動作を確認してください。導入後は `keyveil doctor` の `compositor.config` が `hyprland` であることと、[共通のフォーカス確認](common.md)を実施してください。
