# AppImage 共通手順

## Keyveil を使わない事前準備

[Arch Linux](arch.md)、[Debian](debian.md)、[Ubuntu](ubuntu.md)、[Fedora](fedora.md) の表から、選んだ機能の不足分だけを確認します。既存のサービスやエージェントの提供元を調べ、変更案の承認後に導入してください。管理者権限が必要な場合は実行内容を説明し、利用環境で指定された承認手順に従ってください。

[公式 CI](../../.github/workflows/appimage.yml) は Debian 12 上で x86_64 版を作成します。`uname -m` が配布物の CPU と一致し、ホストの glibc がビルドに対応することを確認します。互換性がなければシステムライブラリを置き換えず、対応ビルドが必要なことを報告してください。

フォントと一部のプラグイン用ライブラリは同梱されています。[表示と入力](../../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)にはホストの libwayland-client、libxkbcommon、Fontconfig、Vulkan ローダーを使います。

通常起動では `/dev/fuse` の読み書きと `fusermount3` などの利用可否を確認します。[同梱ランタイム](https://github.com/AppImage/type2-runtime/blob/20251108/README.md)に `libfuse2` の追加は不要です。FUSE が使えない場合も展開実行できます。

## Keyveil の導入

[公式リリース](https://github.com/T4ko0522/keyveil/releases)または利用者が指定した信頼できるビルドから、対象 CPU の AppImage と同じ版の `.sha256` を取得してください。両方が揃わなければ事前準備の結果を報告して中断してください。以下は x86_64 の新規導入例です。チェックサムの対象ファイル名を確認し、両方を保存したディレクトリで実行します。配置先に既存のファイルやリンクがあれば上書きせず、管理元と復旧方法を確認してください。

```sh
sha256sum -c Keyveil-x86_64.AppImage.sha256 &&
install -Dm755 Keyveil-x86_64.AppImage "$HOME/.local/bin/Keyveil.AppImage" &&
ln -s Keyveil.AppImage "$HOME/.local/bin/keyveil" &&
ln -s Keyveil.AppImage "$HOME/.local/bin/keyveild"
```

対象セッションの PATH に `~/.local/bin` を含め、`command -v keyveil` が作成したリンクを指すことを確認します。FUSE が使えない場合は、以下の AppImage 経由のコマンドに `APPIMAGE_EXTRACT_AND_RUN=1` を付けます（例 `APPIMAGE_EXTRACT_AND_RUN=1 keyveil export systemd`）。Git やキーバインドから起動するときも呼び出し元に設定してください。展開先に実行権限と空き容量が必要です。

## ユーザー設定

初回起動の前に、[全項目を含む config.toml](config.toml) を `${XDG_CONFIG_HOME:-$HOME/.config}/keyveil/config.toml` に配置してください。既存の設定がある場合は、管理元で現在の値を保ち、同じテーブルやキーを重複させずに不足分を補います。

使わない機能や準備が済んでいない連携も設定に残し、スイッチは明示的に `false` にします。デスクトップ通知、アニメーション、監査履歴は本体の既定どおり有効です。引数、作業ディレクトリ、影響の説明は履歴に含めません。

出力名やパス、秒数、認証方式には `false` を指定できません。使う項目だけコメントを外してください。

- 表示先とモニター別の設定では、`DP-1` をコンポジターで確認した出力名に置き換えます。
- [タッチ待ちの監視](../authentication.md#yubikey-のタッチ待ち表示)には確認済みの絶対パスを使います。タッチ待ち・抜き忘れの通知を使う場合は、対応する秒数に正の整数を指定します。
- [AI Sudo の認証方式](../../docs/phase-4-agent-sudo/agent-sudo.md#認証方式の表示と入力)は sudo と PAM の設定に合わせます。認可サービスは別途 [keyveil.json](#認可サービスの設定) で設定します。

`keyveil config check` はファイルがなくても既定値で成功するため、保存先も確認します。

```sh
test -f "${XDG_CONFIG_HOME:-$HOME/.config}/keyveil/config.toml" && keyveil config check
```

成功したら常駐を開始します。すでに稼働中なら `keyveil reload` で常駐プロセスの設定を再読み込みします。[プラグイン](#任意のプラグイン)の変更は別途反映してください。

## 常駐の開始

[セッション共通の準備](../compositor/common.md)を済ませ、`keyveil export systemd` の出力を確認してユーザー unit（既定は `~/.config/systemd/user/keyveild.service`）に保存します。出力には起動・再読み込み両方の展開実行設定が含まれます。

```sh
systemctl --user daemon-reload &&
systemctl --user enable --now keyveild.service &&
systemctl --user is-active keyveild.service &&
keyveil doctor
```

ここまでの手順では認可サービスは導入されません。[表示環境の診断](../compositor/common.md#導入後の自動起動とフォーカス)に失敗した場合や、常駐と通知だけを使う場合は、既存の認証設定を維持してください。

## 認可サービスの設定

対象は systemd が PID 1 で動作し、固定 UID の 1 ユーザーが[コンポジターと logind の条件](../compositor/common.md#認可サービスを使う場合)を満たす環境です。`keyveil.json` には起動方法に合う表示先を 1 つだけ指定します。`uid` は対象ユーザーの `id -u` に置き換えてください。

ユーザー起動の表示先と [AI Sudo のパスワード入力](https://github.com/T4ko0522/keyveil/issues/112)を使うには `v1.0.0` 以降の AppImage が必要です。`v0.1.0` と `v0.1.1` はどちらにも未対応です。利用する版で設定が拒否される場合や、[導入計画](#計画の確認と導入)に必要なファイルがない場合は、既存の認証先を維持してください。

`/usr/bin` に `systemd-sysusers`、`systemd-tmpfiles`、`systemctl`、`getent` と次のコマンドがあることを確認します。AI Sudo 以外の認可サービスには `/usr/lib/systemd/` または `/lib/systemd/` の `systemd-socket-proxyd` も必要です。

| 設定 | 追加で確認するコマンド |
| --- | --- |
| `ai_sudo` | `sudo`、`systemd-run` |
| `sudo` | `sudo` |
| `openpgp` | `gpg`、`gpg-agent` |
| `ssh` | `ssh`、`ssh-add`、`ssh-agent`、`ssh-keygen`、`rm` |
| `git` | `git` |

### ユーザー起動のコンポジター

ログインセッション内で Sway を起動し、通常の `sudo -A` と AI Sudo を使う例です。`executable` には管理者が管理するコンポジター本体の絶対パスを指定します。起動スクリプトや IPC ソケットは指定できません。

```json
{
  "uid": 1000,
  "user_compositor": { "executable": "/usr/bin/sway", "placement": "session" },
  "sudo": true,
  "ai_sudo": true
}
```

`placement` は前景ログインの scope 内なら `session`、systemd のユーザーマネージャー配下なら `user-manager` です。後者では対象ユーザーの座席付きログインが 1 件だけのときに限ります。自動切り替えはありません。

どちらも logind の表示先が `seat0` の前景セッションと一致し、`/run/user/<UID>/wayland-番号` のうち、対象ユーザーと実行ファイルが一致する接続先が 1 つだけ必要です。端末の `WAYLAND_DISPLAY` で認可サービスの表示先は指定できません。

照合にはカーネルの `SO_PEERPIDFD`、systemd の `GetUnitByPIDFD`、対象ユーザーからの `/proc/<PID>/exe` の参照が必要です。同じ UID ・実行ファイル・所属先で起動した別インスタンスが唯一の候補の場合は区別できません。[照合の限界](../../docs/poc/p22-user-wayland/summary.md#信頼の限界)を確認してください。

### システムサービス起動のコンポジター

`compositor_unit` は実際のシステムサービス名、`wayland_socket` はその Wayland ソケットの絶対パスです。`user_compositor` とは併用できません。

SSH は `keys` と `destinations` を指定し、接続先ごとに `port` も記載します。公開鍵認証には `identity` に `keys` 内の鍵名を指定します。Git は登録先の HTTPS URL と、root が管理する CA 証明書ファイルの絶対パスを指定します。設定に秘密鍵やトークンを含めないでください。

```json
{
  "uid": 1000,
  "compositor_unit": "desktop-compositor.service",
  "wayland_socket": "/run/desktop-compositor/wayland-0",
  "ai_sudo": true,
  "sudo": true,
  "openpgp": true,
  "ssh": {
    "keys": ["main"],
    "destinations": {
      "work": { "host": "ssh.example.org", "port": 22, "user": "alice", "identity": "main" }
    }
  },
  "git": {
    "repositories": ["https://git.example.org/team/project.git"],
    "ca_file": "/etc/ssl/certs/ca-certificates.crt"
  }
}
```

### 計画の確認と導入

どちらの起動方法でも、上表から利用する機能を 1 つ以上選び、設定を `keyveil.json` に保存します。一般ユーザーで AppImage 側の `keyveil services plan keyveil.json` を実行し、配置先と専用アカウントを確認してください。ホスト上の実行ファイルや既存ファイル、アカウントとの競合は導入時に検査します。

- ユーザー起動では `/etc/keyveil/compositor.json`、`/opt/keyveil/bin/keyveil-display-connect`、選んだ機能ごとの `-display.socket` が必要です。
- AI Sudo では `/opt/keyveil/bin/` の `keyveil`、`keyveild`、`keyveil-ai-askpass`、`keyveil-sudo-source` と、`keyveil-ai-sudo-source.socket`、`keyveil-ai-sudo-source@.service` を確認します。

承認後、管理者が同じ版の AppImage と設定を root 管理下に配置します。以下は配置先に既存ファイルがない場合の例です。配置後の SHA-256 と設定を管理者が配布元の値・承認内容と再照合し、一致しなければ実行しないでください。

```sh
sudo install -o root -g root -m 0500 "$HOME/.local/bin/Keyveil.AppImage" /root/Keyveil.AppImage &&
sudo install -o root -g root -m 0400 keyveil.json /root/keyveil.json &&
sudo sha256sum /root/Keyveil.AppImage &&
sudo cat /root/keyveil.json
```

確認後、設定を絶対パスで指定します。撤去にも同じ版が必要なため、管理者用の AppImage を保管してください。

```sh
sudo env APPIMAGE_EXTRACT_AND_RUN=1 /root/Keyveil.AppImage services install /root/keyveil.json
```

AI Sudo を選んだ場合は対象ユーザーで `/opt/keyveil/bin/keyveil export systemd` を実行します。出力の `ExecStart` と `ExecReload` が両方とも `/opt/keyveil/bin/keyveild` を使うことを確認します。

この unit は起動元の照合に必要なため、CLI と同じユーザー名前空間で動きます。`NoNewPrivileges` と Unix ソケット限定の通信を維持し、システムコールと名前空間の作成を制限します。通常の AppImage 用 unit の `PrivateTmp`、`ProtectSystem`、`ProtectHome` は使わず、常駐プロセスはユーザー権限でホームなどに書き込めます。この条件を受け入れる場合だけ、先ほどのユーザー unit を出力内容に切り替え、`systemctl --user daemon-reload` と `systemctl --user restart keyveild.service` を実行してください。

- **ユーザー起動**では、ログイン中の対象ユーザーで `/opt/keyveil/bin/keyveil-display-connect --check` を実行し、`ok` を確認します。接続時だけ対象ユーザーの権限で動作するため、Wayland ソケットへの ACL 追加は不要です。
- **システムサービス起動**では、コンポジターの起動時に、選択した専用ユーザーだけに Wayland ソケットへの接続と親ディレクトリの通過を ACL で許可してください。AI Sudo は `keyveil-sudo`、通常の sudo は `keyveil-sudo-input`、ほかは `keyveil-gpg`、`keyveil-ssh`、`keyveil-git` です。ランタイムディレクトリ全体は公開しないでください。

[OpenPGP](../../docs/phase-5-credentials/credentials.md#認証元との接続) と [SSH](../../docs/phase-5-credentials/credentials.md#ssh-の応答先) の鍵は専用の保管先に別途用意します。既存の鍵の移行や認証先の切り替えは自動では行いません。対象ユーザーで `keyveil integrations` を実行し、利用する[認可先](../../docs/phase-6-desktop/desktop.md#診断)が `socket` になってから[個別連携](../authentication.md#導入後の切り替え)を設定してください。ソケットだけでは表示・認証を確認できません。

## AI エージェントと連携する

AI Sudo の実行には `/opt/keyveil/bin/keyveil sudo` を指定します。[MCP](../../docs/phase-12-remote/remote.md#mcp-サーバー) を希望する場合だけ、`config.toml` の `[agent_sudo]` に `mcp = true` を設定し、クライアントに `/opt/keyveil/bin/keyveil mcp` を stdio サーバーとして登録します。

[実行前フック](../../docs/phase-10-agent-integration/agents.md#連携のセットアップ)の登録にはユーザー側の `~/.local/bin/keyveil` を使います。`keyveil agents install <対象>` で差分を確認し、承認後に `--apply` を付けて再実行します。対象は `claude`、`codex`、`opencode`、`pi` です。`keyveil agents status` で登録を確認し、Codex では利用者が `/hooks` で信頼設定を確認します。

## 任意のプラグイン

AppImage には SSH、age、PKCS#11 が同梱され、既定では無効です。必要な認可サービスや鍵を用意した後、`[plugins]` で使う項目の `enable` を `true` にし、[PATH を設定](../../plugin/README.md#有効化と解除)します。解除時は `false` に戻します。AppImage に含まれない `nh.enable` は `false` のままにしてください。

変更後はユーザー側の `~/.local/bin/keyveil plugins apply` で反映し、`~/.local/bin/keyveil plugins list` で有効なものが `active`、無効なものが `disabled` になったことを確認します。

## 更新と削除

進行中の処理を終了し、変更した認証先を元に戻します。撤去する場合は MCP の登録を外し、実行前フックは `keyveil agents uninstall <対象>` で差分を確認してから `--apply` で解除します。プラグインを使っていた場合は設定を戻し、旧版の `~/.local/bin/keyveil plugins apply` で解除します。元の経路が使えることを確認してから、対象ユーザーで `systemctl --user stop keyveild.service` を実行します。

認可サービスを導入した場合だけ、管理者が導入時の版で次を実行します。

```sh
sudo env APPIMAGE_EXTRACT_AND_RUN=1 /root/Keyveil.AppImage services uninstall
```

導入ファイルやソケットのリンクに変更がある場合は削除を中止するため、差分を確認してください。専用アカウントとその識別情報、鍵は残ります。OpenPGP と SSH の鍵保管先は別のデスクトップ UID に引き継げません。不要になった専用ユーザーの ACL は取り消してください。

- 更新時は検証済みの新版に入れ替え、既存のリンクは確認して再利用します。認可サービスを使う場合だけ、システム側も同じ版に揃えて再導入します。認可設定だけの変更も撤去後に再導入します。ユーザー unit を新しい構成に合わせ、`systemctl --user daemon-reload` と `systemctl --user start keyveild.service` を実行します。再診断後に連携を戻し、プラグインを使用する場合は新しい AppImage で再適用します。
- 撤去時は今回有効化した unit を `systemctl --user disable keyveild.service` で解除し、今回配置した unit を取り除きます。以前の unit と実行ファイルがあれば復元し、`systemctl --user daemon-reload` を実行して元の有効状態に戻します。今回作成したリンク、配布物、不要な設定だけを削除してください。
