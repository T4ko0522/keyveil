# デスクトップ統合

- [x] Git HTTPS と一般の sudo の AskPass を個別に有効化する。
- [x] [Polkit と systemd Password Agent の PoC](../poc/p16-desktop-agents/summary.md) で実 Authority の権限とシステム全体の要求への応答を確認する。
- [x] Git ・ sudo AskPass で取消、期限、切断、画面ロック、復旧を隔離検証する。

## 状態連携と操作支援

- [x] [常駐処理](../phase-3-daemon/daemon.md) の公開状態をセッション D-Bus に接続し、初回取得、変更通知、再接続を試す。購読経路で要求を操作できず、コマンドや入力値が流れないことを確認する。
- [x] Niri ・ Hyprland のキーバインドから [表示中の要求](../phase-2-overlay/overlay.md) を呼び出す。要求がないときやロック中に入力欄を開かないことを確認する。
- [x] 効果音、デスクトップ通知、読み上げに対応する。待機リマインダー・抜き忘れ通知の個別設定を確認する。通知や読み上げに入力内容、コマンド、パスが含まれないことを検証する。
- [x] 表示環境と認証経路の[読み取り専用診断](#診断)を追加する。

## 完了条件

仕様の段階 3 を満たし、既存エージェントに戻せる。状態購読や通知を停止しても認証処理が継続する。

## Home Manager の個別設定

`services.keyveil.enable` だけを有効にすると、パッケージと常駐サービスを導入する。ローカルの AI Sudo、`sudo -A`、OpenPGP、SSH、Git HTTPS は先に [NixOS の認可サービス](../../prompts/distribution/nixos.md#認可サービスの設定)を構成する。以下のスイッチは既定で無効。

| `services.keyveil` の項目 | 有効にしたときの変更 |
| --- | --- |
| `gitSigning.openpgp` | Git と GnuPG を有効化し、`gpg.openpgp.program` に `keyveil-gpg` を指定する |
| `gitSigning.ssh` | Git を有効化し、`gpg.ssh.program` に `keyveil-ssh-keygen` を指定する |
| `pinentry` | GnuPG クライアントを有効化する。署名・復号はシステム側の `credentialBroker.openpgp.enable` と `keyveil-gpg` が必要。ユーザーの gpg-agent は変更しない |
| `sshAskpass` | [管理対象の SSH](../phase-5-credentials/credentials.md#ssh-の応答先) 用に `ssh` と `ssh-add` のエイリアスを設定する。プラグイン併用時は `ssh-add` のみ。既存の AskPass は変更しない |
| `gitAskpass` | Git の HTTPS URL をすべて[管理対象の転送](#git-https-の認証先)に切り替える。既存の `GIT_ASKPASS` は変更しない |
| `sudoAskpass` | 一般の `sudo -A` 用に `SUDO_ASKPASS` を設定する。システム側の `credentialBroker.sudo.enable` が必要。AI Sudo は対象外 |
| `sudoAlias` | `sudoAskpass` と併用すると、ローカルの Wayland 対話シェルで `sudo` を `sudo -A` にする |
| `polkitAgent` | グラフィカルセッションで `keyveil-polkit-agent` を起動する。既存のエージェントと登録が競合すると起動に失敗する |
| `gnomeKeyring` | [GCR 4 のプロンプター](../phase-11-desktop-auth/desktop-auth.md#導入と復旧)を起動する。既存のプロンプターとの同時登録はできない |
| `systemdPasswordAgentSystemWide` | `keyveil-systemd-agent --system` を起動し、管理者が許可したユーザーからシステム全体の要求に応答する |
| `claudePreToolUse` | [Claude Code の実行前フック](../phase-10-agent-integration/agents.md#連携のセットアップ)を追加する。Claude Code を有効にし、設定を Home Manager で固定する必要がある |
| `claudeModelDisplay` | Claude Code の固定設定にモデル表示用のセッションフックを追加する |
| `codexPreToolUse` | `programs.codex.hooks` に Bash の実行前フックを追加する。Codex での信頼確認が必要 |
| `opencodeModelDisplay`、`opencodePreToolUse` | OpenCode のモデル表示と実行前フックをプラグインとして個別に配置する |
| `installSkill` | `$XDG_DATA_HOME/keyveil/skills/keyveil-sudo/SKILL.md` に [AI Sudo の Skill](../../skills/keyveil-sudo/SKILL.md) を配置する |
| `settings.plugins.ssh.enable` | [対話ログイン用の ssh](../../plugin/ssh/README.md) を優先し、入力から接続完了まで表示する |
| `settings.plugins.age.enable` | [age と agenix の YubiKey 復号](../../plugin/age/README.md) で PIN 入力とタッチ待ちを表示する |
| `settings.plugins.pkcs11.enable` | [PIV と PKCS#11](../../plugin/pkcs11/README.md) のツールを優先する |
| `settings.plugins.nh.enable` | NixOS で [nh の適用前プレビュー](../../plugin/nh/README.md) を有効にする |

Polkit にはローカルのアクティブなセッションを示す `XDG_SESSION_ID` と libpolkit-agent が必要。認証候補が複数ある場合は表示された UID から 1 つを入力する。既存エージェントの停止や復元は自動で行わない。

[同梱プラグインの設定](../../plugin/README.md) は Home Manager の適用時に反映する。

### 端末での sudo

Home Manager で管理する Bash、Zsh、Fish で毎回 `-A` を付けずにパスワード入力画面を使うには、`services.keyveil.sudoAskpass` と `services.keyveil.sudoAlias` を両方有効にし、新しいシェルを開く。起動時に `SUDO_ASKPASS` が同じパッケージの実行可能なヘルパーを指す場合だけ設定する。SSH、Wayland のない端末、非対話シェル、既存の `sudo` エイリアスや関数には干渉しない。端末でパスワードを入力する場合は `command sudo` を使う。

### config.toml

`services.keyveil.enable = true;` のとき、Home Manager は `services.keyveil.settings` を統合して `$XDG_CONFIG_HOME/keyveil/config.toml` を生成する。既存のファイル管理を続ける場合は `settings` を省略するか `{ }` にする。

```nix
services.keyveil.settings = {
  overlay.output = "DP-1";
  touch.openpgp_detector = true;
};
```

表示先の `overlay` と [OpenPGP のタッチ待機](../phase-3-daemon/daemon.md#openpgp-のタッチ待機)の `touch` は別々のモジュールに書ける。適用後は `keyveil config check` で設定を検証できる。

### systemd Password Agent

`/run/systemd/ask-password` のシステム要求だけを扱う。ユーザー向けの要求は発行元を認証できないため、`--user` は受け付けない。以前の Home Manager 設定に `services.keyveil.systemdPasswordAgent` がある場合は削除する。

入力は既定でマスクし、`Echo=yes` なら表示する。`Silent=yes` が優先され、入力文字数や表示ボタンも出さない。Keyveil は応答をキャッシュしない。

システム向けを使うには、NixOS 側で `inputs.keyveil.nixosModules.default` を読み込み、`services.keyveil.enable = true;` と `services.keyveil.systemdPasswordAgent.users = [ "alice" ];` を設定する。`alice` を信頼するユーザー名に置き換え、適用後に再ログインする。Home Manager 側で `services.keyveil.systemdPasswordAgentSystemWide = true;` を設定する。

`keyveil-password` グループに所属するプロセスは、画面を経由せずに任意のシステム要求に回答・取消できる。権限を与える相手を限定する。応答時は systemd が接続ごとに root で `keyveil-systemd-agent --reply` を起動し、root 所有の要求と応答先を再確認する。ログイン前や起動時のディスク解除は対象外。

既存エージェントと併用すると最初の応答が採用される。元に戻すには該当する Home Manager の設定を無効化する。システム向けの許可を撤回するときは、進行中の応答を終了し、NixOS 側のユーザー一覧から外して既存のログインセッションを終了する。空の一覧では応答用ソケットを設置しない。

## Home Manager を使わない場合

以下はユーザー側の常駐処理とクライアントを Cargo で導入する手順。リポジトリのルートから同じインストール先に配置する。[認可サービス](../phase-7-compatibility/compatibility.md#認可サービスの導入と復旧)は別途管理者による導入が必要。[表示環境とホスト側の前提](../phase-7-compatibility/compatibility.md#機能ごとに残る依存)も確認する。

```sh
cargo install --locked --path crates/cli --bin keyveil
cargo install --locked --path crates/daemon --bin keyveild
cargo install --locked --path crates/credentials --bins
```

次のコマンドは CLI と同じディレクトリにある実行ファイルを絶対パスで指定し、設定を標準出力に書く。ファイルの変更やサービスの起動は行わない。

- `keyveil export systemd` の出力先はユーザーの systemd 設定ディレクトリにある `keyveild.service`。既定は `~/.config/systemd/user/keyveild.service`。セッション情報をユーザーサービスに渡せることを確認し、配置後に `systemctl --user daemon-reload` と `systemctl --user enable --now keyveild.service` で有効化する。
- 対象の認可サービスと鍵を準備した後、`keyveil export git-signing` の出力を Git のユーザー設定に取り込むと、OpenPGP と SSH の署名プログラムを指定できる。自動署名、署名形式、Pinentry は変更しない。既存の一時サービスやリポジトリ固有の指定がある場合は[移行判断](../adr/0002-host-integration.md)を先に確認する。

## 診断

`keyveil integrations` は実行した作業ツリーの Git 署名設定、gpg-agent.conf の Pinentry 指定、AskPass の指定を調べる。Git が入力を求める際の候補は [Git の優先順](https://git-scm.com/docs/gitcredentials) に従い、`GIT_ASKPASS`、`core.askPass`、`SSH_ASKPASS` の順で判定する。`configured` は実行可能なファイルの名前が Keyveil と一致、`other` は別の経路、`unset` は指定なし、`unavailable` は指定先が利用不能、`unknown` は判定不能を示す。デスクトップに直接指定した `keyveil-pinentry`、`keyveil-ssh-askpass`、`keyveil-git-askpass` は `unmanaged` と表示する。SSH で AskPass が禁止されている場合や Git の指定が空の場合は `disabled` になる。稼働中のエージェントへの反映や認証の成功は確認しない。

`sudo.ai.broker`（AI Sudo）、`sudo.broker`（通常の sudo）、`gpg.broker`、`ssh.broker`、`git.broker` は、対象ユーザー所有でモードが `0600` のソケットがあれば `socket`、それ以外は `unavailable` を示す。診断時には接続しない。操作時にシステムマネージャーと表示セッションを照合する。

`git.signing.scope` は選択中の署名形式（OpenPGP または SSH）で使うプログラムの設定元を示す。例えば `local` はリポジトリ、`global` はユーザー設定。ほかの署名形式では、形式自体の設定元を示す。

`keyveil doctor` はこれに常駐処理、セッション、表示環境、システムコマンド、USB、タッチ待機ファイル、sudo の PAM 構成を加える。`pam.u2f` は sudo の auth 設定と参照先にあるモジュール名、`yubico.usb` はベンダー ID の有無を示す。指定したフォントを読めない場合や空の場合は `fonts` が `unavailable` になる。それ以外で未指定のフォントがあれば `system` とし、代替フォントの有無までは判定しない。登録情報を読まず、認証を試行しない。

`wayland.presentation` は時刻付きの表示通知に必要なプロトコルの有無を示す。`doctor` が成功しても、実際に時刻付きの通知が届くことまでは保証しない。

ユーザー起動のコンポジターでは対象のログインユーザーで `keyveil-display-connect --check`（AppImage は `/opt/keyveil/bin/keyveil-display-connect --check`）を実行する。`ok` はその時点で[表示先の実行ファイルとセッションの所属条件](../phase-8-security/security.md#起動照合)を確認できたことを示す。認可サービスは実際の要求時にも照合する。

`compositor.config` は環境から判定した接続先の種類を示す。複数指定は `ambiguous`、不正な指定は `invalid`、未指定は `unset`。これらの場合、出力と配列の取得にコンポジター固有の IPC を使わない。実際の接続可否はこの項目では判定しない。

`keyveil doctor` と `keyveil integrations` はどちらも `--json` で項目名と状態の一覧を返す。`doctor` は設定、指定されたフォント、デーモン、logind のセッション、Wayland の layer shell のどれかが利用できない場合に終了コード 1 を返す。その他の項目は参考情報で、`integrations` は未設定でも 0 を返す。不正な引数はどちらも 2。

## セッション D-Bus

`keyveild` はバス名とインターフェース名 `org.keyveil.Status1`、オブジェクト `/org/keyveil/Status1` の読み取り専用プロパティ `Snapshot` に [CLI と同じ JSON](../phase-3-daemon/daemon.md#状態購読と設定) を返す。`PropertiesChanged` を購読し、初回とサービスの所有者が変わったときに現在値を読み直す。要求の操作はできない。

## Git HTTPS の認証先

認証情報を含まない HTTPS URL を登録する。ポートとリポジトリのパスを含めて完全一致が必要。末尾のスラッシュ、クエリ、URL エンコード、リダイレクトは受け付けない。

- NixOS では `services.keyveil.credentialBroker.git.enable` を有効にし、同じ設定の `repositories` に URL を指定する。`caFile` の既定値はシステムの CA 証明書。
- [AppImage](../../prompts/distribution/appimage.md#認可サービスの設定) では `keyveil.json` の `git.repositories` と `git.ca_file` が両方必要。後者には root 管理の CA 証明書ファイルの絶対パスを指定する。

個別に切り替える場合は `git clone keyveil::https://example.org/team/project.git` のように `keyveil::` を付ける。Home Manager の `gitAskpass` を有効にすると通常の `https://` も同じ経路になり、未登録のリポジトリは公開されていても取得できない。元の HTTPS に戻すにはこの設定を外し、明示した接頭辞をリモートの URL から取り除く。

専用 UID の Git が要求したプロトコル、ホスト、ポートとパスを照合する。画面で取得・送信の別と URL を確認し、ユーザー名とパスワードまたはトークンを入力する。デスクトップの作業ツリー、設定、フックはサービスに渡さない。入力は同じ操作の HTTPS 転送でだけ利用し、デスクトップの `git credential fill` や AskPass の直接起動には返さない。

操作ごとに `/run/keyveil-git` に一時 bare リポジトリを取得するため、転送にはリポジトリを収容する空き容量と 120 秒以内に処理できる通信環境が必要。送信はブランチとタグに限り、取得時の先端が変わっていた場合や、複数の更新を一括で受理できない場合は拒否する。

[隔離 VM](../../poc/agent/src/bin/managed/git.rs)で TLS と認証を要求する Git サーバーに接続し、`clone`、`push`、`fetch` と送信後の先端の一致を確認した。`feature@work` ブランチと `機能` タグを含む一括送信も確認した。未登録 URL、別名の証明書、リダイレクトは入力前に拒否した。サーバー側の削除拒否を呼び出し元へ伝え、入力取消・ロック・切断後は更新が残らないことと後続の送信成功を確認した。

## sudo の応答先

一般の `sudo -A` では AskPass が sudo から継承した書き込み FD をサービスに渡す。専用 UID の画面が元のパイプへ直接答える。ユーザー側の AskPass が受け取るのは終了状態だけ。sudoers と PAM の設定は管理者が維持する。

プロセスとパイプの照合には、一般の sudo で `keyveil-sudo-source@`、[AI Sudo と nh](../phase-4-agent-sudo/agent-sudo.md#現行の起動条件) で `keyveil-ai-sudo-source@` を使う。この照合サービスだけが特権プロセスの procfs を調べるために `CAP_SYS_PTRACE` と `CAP_DAC_READ_SEARCH` を持ち、表示も入力も扱わない。表示前と返却直前に、設定した sudo の実行ファイル、親子関係、ホストの実効 UID 0、root 所有で非公開の匿名パイプとその読み手を照合する。照合できなければ拒否する。

[隔離 VM](../../poc/agent/src/bin/managed/sudo.rs)で標準の sudo と試験用 PAM を使用した。直接の要求、Esc、ロックでは対象は起動しなかった。入力後とキャッシュ利用時に各 1 回実行し、`sudo -k` 後の `sudo -n` は拒否した。

## 移行前の AskPass の隔離検証

[P10 の隔離手順](../poc/p10-secret-input/implementation.md) で対象を `keyveil-git-askpass` と `keyveil-sudo-askpass` に替え、各バイナリを直接起動した。

- `--askpass --clipboard` で入力、折りたたみ、模擬 logind のロックによる破棄と次の要求への応答を確認した。
- `--askpass --clipboard --lifecycle` で入力後の Esc と 120 秒の期限切れを確認した。どちらも終了コード 1 で標準出力は空、次の要求では新しい入力だけを返した。
- `keyveil-credentials` の `response_disconnect` で表示待ち中の応答先切断を確認した。
