# セッション共通の準備

Keyveil の導入前に、対象ユーザーの Wayland セッションで確認します。ディスプレイマネージャー、Home Manager、UWSM など既存の起動方法を優先してください。未導入なら OS が提供する対象コンポジターと Wayland セッションを確認します。変更は承認された不足分に限り、生成される設定や unit は管理元で変更します。

## 常駐と通知

1. `systemctl --user is-system-running` と `busctl --user list` でユーザーマネージャーとセッションバスへの接続を確認します。`degraded` なら失敗した unit を確認してください。
2. `loginctl show-session "$XDG_SESSION_ID" -p Type -p Remote -p Active -p LockedHint` で対象のログインが有効（`Active=yes`）かつ未ロック（`LockedHint=no`）か確認します。ID がなければログイン経路を調べ、他のセッションの ID を流用しないでください。
3. コンポジター別の手順で出力を確認し、`systemctl --user is-active graphical-session.target` がセッション中だけ `active` になることを確認します。

同じユーザーのセッションはユーザーマネージャーと `$XDG_RUNTIME_DIR/keyveil/daemon.sock` を共有します。複数のセッションがある場合は環境を上書きせず、対象を 1 つに絞ってください。

## 環境変数の引き継ぎ

`keyveild.service` の起動前に、`XDG_RUNTIME_DIR`（絶対パス）、`XDG_SESSION_ID`、`WAYLAND_DISPLAY` と次の識別変数 **1 つだけ** がユーザーマネージャーに渡ることを確認します。端末とサービスの起動環境を照合し、環境変数の値は報告や記録に残さないでください。

| コンポジター | 識別変数 | `keyveil doctor` の `compositor.config` |
| --- | --- | --- |
| [Sway](sway.md) | `SWAYSOCK`（絶対パス） | `sway` |
| [Niri](niri.md) | `NIRI_SOCKET`（絶対パス） | `niri` |
| [Hyprland](hyprland.md) | `HYPRLAND_INSTANCE_SIGNATURE` | `hyprland` |

既存のセッション管理で引き継げる場合は追加不要です。不足する場合は、コンポジターの起動処理で `graphical-session.target` が始まる前に渡してください。次は Sway の例です。他のコンポジターでは末尾を表の変数名に置き換えます。

```sh
dbus-update-activation-environment --systemd XDG_RUNTIME_DIR XDG_SESSION_ID WAYLAND_DISPLAY SWAYSOCK
```

不要な識別変数は空文字でも競合します。設定元を修正し、他のセッションで使っていないことを確認してから `systemctl --user unset-environment 変数名` で残った変数だけを削除します。起動済みのプロセスには反映されません。作業中の要求を終了し、再ログイン後にも引き継ぎを確認してください。

## 認可サービスを使う場合

AI Sudo、`sudo -A`、OpenPGP、SSH、Git HTTPS には追加の条件があります。以下を満たさない場合は既存の認証先を維持し、常駐と通知の準備を進めてください。

- `systemctl show desktop-compositor.service -p ActiveState -p MainPID` の `desktop-compositor.service` を実際の **システムサービス** 名に置き換えます。サービスが `active` で、Wayland ソケットの接続相手が対象ユーザーのコンポジター本体であり、その PID が `MainPID` と一致する必要があります。
- その PID が属する logind セッションは `Type=wayland`、`Remote=no`、`Active=yes`、`LockedHint=no` が必要です。ユーザーサービスや TTY から起動しただけでは条件を満たしません。

[AppImage](../distribution/appimage.md#認可サービスの設定) または [NixOS](../distribution/nixos.md#認可サービスの設定) の手順で、専用ユーザーのソケットアクセスも確認してください。

## 導入後の自動起動とフォーカス

配布版の `keyveild.service` は `graphical-session.target` から起動し、コンポジター側で二重起動しないでください。`systemctl --user is-active keyveild.service` が `active` になったら、対象の端末で `keyveil doctor` を実行します。

- `daemon`、`logind`、`systemd.user`、`wayland.layer_shell` が `available` か確認します。AI Sudo では時刻付きの表示確認が必要なため `wayland.presentation` も確認します。
- `compositor.config` は端末の環境から判定した種類です。`ambiguous` は複数指定、`unset` は未指定、`invalid` は不正な指定です。終了コードだけで判断せず、実際の接続は各コンポジターの出力照会で確認します。

キーバインドは任意です。空いているキーを選び、コンポジターから `keyveil` を解決できない場合は CLI の絶対パスを使います。[FUSE を使わない AppImage](../distribution/appimage.md#keyveil-の導入) では `env APPIMAGE_EXTRACT_AND_RUN=1 keyveil focus` を起動します。Niri の `spawn` には各引数を個別に渡してください。

`keyveil focus` は表示中の要求にフォーカスを求めます。対象がない場合やロック中は要求が拒否されます。入力画面でキー操作後に入力でき、閉じるか折りたたむと背面に入力が戻ること、ホバーだけでは入力先が変わらないことを確認してください。
