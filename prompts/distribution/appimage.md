# AppImage 共通手順

## Keyveil を使わない事前準備

OS 別のパッケージ表から、利用者が選んだ機能に必要な未導入パッケージだけを選んでください。既存のサービスやエージェントの提供元を調べ、変更案の承認後に導入してください。管理者権限が必要な場合は実行内容を説明し、利用環境で指定された承認手順に従ってください。

この配布版にはフォントを同梱し、共有ライブラリはホストのものを使います。対象 CPU とビルド元（CI は Debian 12）の glibc 互換性を確認し、[表示環境の前提](../../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)に従って libwayland-client、libxkbcommon、Fontconfig、Vulkan ローダーの不足分を OS のパッケージで補ってください。glibc が非互換ならシステムライブラリを置き換えず、対応ビルドが必要であることを報告してください。

[AppImage の FUSE 案内](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)に沿って、`/dev/fuse` の有無と実行ユーザーのアクセス権を確認してください。FUSE 2 の追加は配布版で必要と確認できるまで保留し、必要な場合は OS 別の候補を使って既存の FUSE 3 を維持してください。

## Keyveil の導入

[公式リリース](https://github.com/T4ko0522/keyveil/releases)または利用者が指定した信頼できるビルドから、対象 CPU の AppImage と同名の `.sha256` を取得してください。両方が揃わなければ事前準備の結果を報告して中断してください。以下は x86_64 の新規導入例です。既存ファイルがある場合は上書きせず、管理元と復旧方法を確認してください。

```sh
sha256sum -c Keyveil-x86_64.AppImage.sha256 &&
install -Dm755 Keyveil-x86_64.AppImage "$HOME/.local/bin/Keyveil.AppImage"
```

検証と配置に成功したら、同じディレクトリで必要な名前から本体へのシンボリックリンクを作成してください。CLI とデーモンには次の 2 つが必要です。

```sh
cd "$HOME/.local/bin" &&
ln -s Keyveil.AppImage keyveil &&
ln -s Keyveil.AppImage keyveild
```

`~/.local/bin` が対象セッションの PATH にあることを確認してください。`keyveil export systemd` の出力を確認してから[ユーザーサービスを有効化](../../docs/phase-6-desktop/desktop.md#home-manager-を使わない場合)してください。常駐サービスは権限昇格を禁止したまま一時展開して起動します。展開先に実行権限と空き容量が必要です。

ここまでの手順では認可サービスは導入されません。常駐と通知だけを使う場合は既存の認証設定を維持してください。

## 認可サービスの設定

対象は systemd が PID 1 で動作し、固定 UID を持つ 1 ユーザーがローカルでログインする環境です。コンポジターは対象ユーザーの権限でシステムサービスの `MainPID` として動作し、logind でセッションが有効かつ未ロックである必要があります。ユーザーサービスやログインシェルから起動したコンポジターだけでは使えません。

`/usr/bin` に `systemd-sysusers`、`systemd-tmpfiles`、`systemctl`、`getent` と選んだ機能のコマンドがあることを確認してください。AI Sudo 以外の認可サービスには `systemd-socket-proxyd` も必要です。

次の例を `keyveil.json` に保存します。`uid`、`compositor_unit`、`wayland_socket` を実環境に合わせ、`ai_sudo`、`sudo`（通常の `sudo -A`）、`openpgp`、`ssh`、`git` から使う項目だけを 1 つ以上残してください。SSH の接続先と鍵名、Git の HTTPS URL とシステムの CA 証明書のパスも確認し、秘密鍵やトークンは記載しないでください。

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

一般ユーザーで `keyveil services plan keyveil.json` を実行し、配置先と専用アカウントを確認してください。システムへの変更はありません。導入時に既存ファイルや管理外の同名アカウントと競合すると処理を中止します。

承認後、管理者が同じ版の AppImage と設定を root 管理下に配置します。以下は新規導入例です。配置した AppImage の SHA-256 が信頼できる配布元の値と一致し、設定内容が承認済みのものと一致することを管理者が再確認してください。

```sh
sudo install -o root -g root -m 0500 "$HOME/.local/bin/Keyveil.AppImage" /root/Keyveil.AppImage &&
sudo install -o root -g root -m 0400 keyveil.json /root/keyveil.json &&
sudo sha256sum /root/Keyveil.AppImage &&
sudo cat /root/keyveil.json
```

確認後、設定を絶対パスで指定します。

```sh
sudo env APPIMAGE_EXTRACT_AND_RUN=1 /root/Keyveil.AppImage services install /root/keyveil.json
```

AI Sudo を選んだ場合は対象ユーザーで `/opt/keyveil/bin/keyveil export systemd` を実行します。出力の `ExecStart` と `ExecReload` がどちらも `/opt/keyveil/bin/keyveild` を使うことを確認し、先ほどのユーザー unit をこの出力に切り替えてください。`systemctl --user daemon-reload` と `systemctl --user restart keyveild.service` を実行します。AI Sudo は CLI と常駐プロセスの両方が同じ root 管理の場所にあることを確認します。

コンポジターの起動時に、選択した専用ユーザーだけに Wayland ソケットへの接続と親ディレクトリの通過を ACL で許可してください。AI Sudo は `keyveil-sudo`、通常の sudo は `keyveil-sudo-input`、ほかは `keyveil-gpg`、`keyveil-ssh`、`keyveil-git` です。ランタイムディレクトリ全体は公開しないでください。

[OpenPGP](../../docs/phase-5-credentials/credentials.md#認証元との接続) と [SSH](../../docs/phase-5-credentials/credentials.md#ssh-の応答先) の鍵は専用の保管先に別途用意します。既存の鍵の移行や認証先の切り替えは自動では行いません。対象ユーザーで `keyveil integrations` を実行し、利用する[認可先](../../docs/phase-6-desktop/desktop.md#診断)が `socket` になってから[個別連携](../authentication.md#導入後の切り替え)を設定してください。ソケットだけでは表示・認証を確認できません。

## 更新と削除

進行中の処理を終了し、先に変更した認証先を戻します。対象ユーザーで `systemctl --user stop keyveild.service` を実行し、認可サービスを導入した場合は管理者が導入時の版で次を実行します。導入ファイルが変更されている場合は削除を中止するため、差分を確認してください。専用アカウントとその識別情報、鍵は残ります。OpenPGP と SSH の鍵保管先は別のデスクトップ UID に引き継げません。

```sh
sudo env APPIMAGE_EXTRACT_AND_RUN=1 /root/Keyveil.AppImage services uninstall
```

不要になった専用ユーザーの ACL は取り消してください。更新時は管理元を確認し、今回配置した AppImage をユーザー側とシステム側で同じ新版に入れ替え、既存のリンクは確認して再利用します。設定の変更も削除後に再導入します。認可サービスとユーザー unit を新しい構成に合わせ、`systemctl --user daemon-reload` と `systemctl --user start keyveild.service` を実行して再診断してください。

撤去時は以前の unit と実行ファイルを戻して `systemctl --user daemon-reload` を実行します。元の有効状態を復元して、今回作成したリンクと配布物だけを削除してください。
