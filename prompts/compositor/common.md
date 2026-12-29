# セッション共通の準備

Keyveil の導入前に、対象ユーザーの Wayland セッションで確認します。ディスプレイマネージャー、Home Manager、UWSM など既存の起動方法を優先してください。未導入なら OS が提供する対象コンポジターと Wayland セッションを確認します。変更は承認された不足分に限り、生成される設定や unit は管理元で変更します。

## 常駐と通知

1. `systemctl --user is-system-running` と `busctl --user list` でユーザーマネージャーとセッションバスへの接続を確認します。`degraded` なら失敗した unit を確認してください。
2. `loginctl show-session "$XDG_SESSION_ID" -p Type -p Remote -p Active -p LockedHint` で対象のログインが有効（`Active=yes`）かつ未ロック（`LockedHint=no`）か確認します。ID がなければログイン経路を調べ、他のセッションの ID を流用しないでください。
3. `systemctl --user is-active graphical-session.target` がセッション中だけ `active` になることを確認します。
4. 表示には layer shell（`zwlr_layer_shell_v1`）、AI Sudo にはさらに時刻付きの表示通知（`wp_presentation`）が必要です。`wayland-info` があれば出力にこれらの名前があるか調べます。なければ本体の導入後に [`keyveil doctor` で確認](#導入後の自動起動とフォーカス)してください。

同じユーザーのセッションはユーザーマネージャーと `$XDG_RUNTIME_DIR/keyveil/daemon.sock` を共有します。複数のセッションがある場合は環境を上書きせず、対象を 1 つに絞ってください。

## 環境変数の引き継ぎ

`keyveild.service` の起動前に、`XDG_RUNTIME_DIR`（絶対パス）、`XDG_SESSION_ID`、`WAYLAND_DISPLAY` がユーザーマネージャーに渡ることを確認します。端末とサービスの起動環境を照合し、環境変数の値は報告や記録に残さないでください。

既存のセッション管理で引き継げる場合は追加不要です。不足する場合は、コンポジターの起動処理で `graphical-session.target` が始まる前に渡してください。

```sh
dbus-update-activation-environment --systemd XDG_RUNTIME_DIR XDG_SESSION_ID WAYLAND_DISPLAY
```

### コンポジター固有の IPC（任意）

既定の表示先はコンポジターが選びます。Wayland で出力名が取得できれば `overlay.output` で固定できます。どちらも以下の IPC 変数は不要です。[ローカルの AI Sudo と認可サービスの入力画面](../../docs/phase-2-overlay/overlay.md#表示設定と操作)には、依頼元のテーマや出力先の指定は反映されません。

要求開始時の作業モニターの選択（`follow_active_output`）、モニター別設定、全画面判定、キーボード配列の表示には固有の IPC を使います。利用する場合だけ、上のコマンドに対象セッションの変数を 1 つ追加し、リンク先の手順で出力を照会してください。全画面状態が不明な場合も `hide_on_fullscreen = true` では表示が隠れます。

| コンポジター | 識別変数 | `keyveil doctor` の `compositor.config` |
| --- | --- | --- |
| [Sway](sway.md) | `SWAYSOCK`（絶対パス） | `sway` |
| [Niri](niri.md) | `NIRI_SOCKET`（絶対パス） | `niri` |
| [Hyprland](hyprland.md) | `HYPRLAND_INSTANCE_SIGNATURE` | `hyprland` |

不要な識別変数は空文字でも競合します。設定元を修正し、他のセッションで使っていないことを確認してから `systemctl --user unset-environment 変数名` で残った変数だけを削除します。起動済みのプロセスには反映されません。作業中の要求を終了し、再ログイン後にも引き継ぎを確認してください。

## 認可サービスを使う場合

AI Sudo、`sudo -A`、OpenPGP、SSH、Git HTTPS には追加の条件があります。以下を満たさない場合は既存の認証先を維持し、常駐と通知の準備を進めてください。

- logind セッションが `Type=wayland`、`Remote=no`、`Active=yes`、`LockedHint=no` の状態で確認します。
- **ユーザーが起動する場合**は、[NixOS](../distribution/nixos.md#ユーザー起動のコンポジター) で標準の Niri または Sway の片方だけが有効なら自動選択できます。それ以外では `services.keyveil.userCompositor`、[AppImage](../distribution/appimage.md#ユーザー起動のコンポジター) では `user_compositor` に実行ファイルと所属先を指定します。認証先を切り替える前に `keyveil-display-connect --check`（AppImage は `/opt/keyveil/bin/keyveil-display-connect --check`）で `seat0` の前景セッションと接続相手の照合結果を確認します。
- **システムサービスとして起動する場合**は `systemctl show desktop-compositor.service -p ActiveState -p MainPID` に実際のサービス名を指定します。`active` なサービスの `MainPID` が Wayland 接続相手の PID と一致し、そのプロセスが対象ユーザーの UID で動作して対象のログインセッションに属する必要があります。専用ユーザーのソケットアクセスも確認してください。

起動方法に合う表示先の指定は [NixOS](../distribution/nixos.md#認可サービスの設定) または [AppImage](../distribution/appimage.md#認可サービスの設定) の手順で確認してください。

## 導入後の自動起動とフォーカス

配布版の `keyveild.service` は `graphical-session.target` から起動し、コンポジター側で二重起動しないでください。`systemctl --user is-active keyveild.service` が `active` になったら、対象の端末で `keyveil doctor` を実行します。

- `daemon`、`logind`、`systemd.user`、`wayland.layer_shell` が `available` か確認します。AI Sudo では時刻付きの表示確認が必要なため `wayland.presentation` も確認します。
- `compositor.config` は端末の環境にある固有 IPC の設定です。利用しない場合は `unset` のまま進められます。`ambiguous` は複数指定、`invalid` は不正な指定です。認可用の表示先は[別途確認](#認可サービスを使う場合)してください。

キーバインドは任意です。空いているキーを選び、コンポジターから `keyveil` を解決できない場合は CLI の絶対パスを使います。[FUSE を使わない AppImage](../distribution/appimage.md#keyveil-の導入) では `env APPIMAGE_EXTRACT_AND_RUN=1 keyveil focus` を起動します。

`keyveil focus` は表示中の要求にフォーカスを求めます。対象がない場合やロック中は要求が拒否されます。入力画面でキー操作後に入力でき、閉じるか折りたたむと背面に入力が戻ること、ホバーだけでは入力先が変わらないことを確認してください。
