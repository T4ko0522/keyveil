# 認証の準備と連携

## 事前準備

選んだ機能だけを対象に、OS 別の手順で不足するツールを導入してください。既存の認証先や署名方式はこの段階で変更しません。秘密鍵の新規作成やデバイスへの登録が必要なら、利用者の鍵管理方針を確認し、未準備の機能として切り分けてください。

### sudo

利用者が端末で `sudo -v` を実行できることを確認してください。認証のキャッシュがある場合、入力の確認は保留してください。通常の sudo での[タッチ待ち表示](#yubikey-のタッチ待ち表示)は単独で使えます。[パスワード入力](#パスワード入力)には `sudo -A` と専用の認可サービスが必要です。

AI Sudo を使う場合は、[追加の前提](../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)に従い、制御端末、cgroup v2、procfs、systemd ユーザーマネージャーを確認してください。導入のために sudoers を緩和したり、PAM を書き換えたりしないでください。

AI Sudo のパスワード入力には専用の `keyveil-ai-askpass` と照合サービスが必要です。[AppImage の導入計画](distribution/appimage.md#計画の確認と導入)で両方を確認してください。[v0.1.0](https://github.com/T4ko0522/keyveil/issues/112) など両方が揃わない版ではパスワード入力を使えません。通常の sudo 用の `SUDO_ASKPASS` では代用できません。

### GPG と Git 署名

OpenPGP を選んだ場合は GnuPG と gpg-agent を確認します。既存のデスクトップ環境では `gpgconf --list-dirs homedir` が示す場所の [Pinentry 指定](https://www.gnupg.org/documentation/manuals/gnupg/Agent-Options.html)を維持してください。Keyveil の署名・復号には[専用の鍵保管先と agent](../docs/phase-5-credentials/credentials.md#認証元との接続)を使います。デスクトップの `gpg --list-secret-keys` では専用の鍵の準備状況を確認できません。

Git 署名を使う場合は、対象リポジトリで `git config --show-origin --get` に続けて `gpg.format`、`gpg.openpgp.program`、`gpg.program`、`gpg.ssh.program`、`user.signingkey` を個別に調べます。SSH 署名には OpenSSH と登録する鍵名が必要です。署名方式は維持し、自動署名を有効にしないでください。

### Git HTTPS と SSH

- Git HTTPS では Git、登録する HTTPS URL、システムの CA 証明書を確認してください。既存の credential helper と [AskPass の優先順位](https://git-scm.com/docs/gitcredentials)を確認し、保存済みの資格情報は取り出さないでください。
- SSH では既存の接続先と鍵の管理方法を確認してください。管理する接続先の別名と確認済みのホスト鍵、保護された保管先で使う鍵名を決めます。デスクトップの agent や秘密鍵の自動移行は行いません。

### YubiKey を使う場合

用途を確認し、対象ユーザーの権限で検出を試してください。必要に応じて YubiKey Manager CLI の `ykman list` で確認し、認識しなければ OS のデバイスアクセス規則と選択したインターフェースを調べてください。デバイス全体への書き込み権限は付与しないでください。

- OpenPGP では `gpg --card-status` でカードを確認してください。認識できない場合は scdaemon と既存のスマートカードサービスの構成を確認してください。
- sudo のタッチ認証では管理者に [pam-u2f](https://developers.yubico.com/pam-u2f/) の有効化、本人の登録、予備の認証経路を確認してください。未設定なら[管理者の判断](../docs/adr/0002-host-integration.md)に分けてください。タッチ待ちを表示する場合は、sudo の PAM 設定と実際の認証時の動作から、pam-u2f が開閉する待機ファイルの絶対パスを特定してください。USB 検出だけでは認証やタッチ待機を確認できません。

## 導入後の切り替え

進行中の処理を終了し、[NixOS](distribution/nixos.md#認可サービスの設定) または [AppImage](distribution/appimage.md#認可サービスの設定) で導入した認可サービスと `keyveil integrations` の結果を照合してください。`socket` はソケットの存在・所有者・権限の確認結果です。`unavailable` の場合や[表示先の条件](compositor/common.md#認可サービスを使う場合)を満たさない場合は、既存の認証先を維持してください。

AppImage では `~/.local/bin` で、使うクライアント名から同じディレクトリの `Keyveil.AppImage` へリンクを追加します（例 `ln -s Keyveil.AppImage "$HOME/.local/bin/keyveil-gpg"`）。既存のリンクは参照先を確認してください。AI Sudo と通常の sudo には認可サービスと一緒に配置した次表の実行ファイルを使います。

| 機能 | 対象のソケット | [Home Manager](../docs/phase-6-desktop/desktop.md#home-manager-の個別設定) | AppImage |
| --- | --- | --- | --- |
| AI Sudo | `sudo.ai.broker` | システム側で `sudoBroker` を設定 | `/opt/keyveil/bin/keyveil sudo` と同じ場所の `keyveild` を使用 |
| 通常の sudo | `sudo.broker` | `sudoAskpass` | `SUDO_ASKPASS=/opt/keyveil/bin/keyveil-sudo-askpass` をエクスポート |
| GPG 署名・復号 | `gpg.broker` | `pinentry` で GnuPG を導入 | `keyveil-gpg` |
| Git 署名 | `gpg.broker` または `ssh.broker` | `gitSigning` | `keyveil-gpg` と `keyveil-ssh-keygen` を用意し、[`keyveil export git-signing`](../docs/phase-6-desktop/desktop.md#home-manager-を使わない場合) の出力を確認して適用 |
| Git HTTPS | `git.broker` | [全 HTTPS URL を切り替える](../docs/phase-6-desktop/desktop.md#git-https-の認証先)場合だけ `gitAskpass` | `git-remote-keyveil` |
| SSH | `ssh.broker` | `sshAskpass` | `keyveil-ssh`、`keyveil-ssh-add` |

- AI Sudo の `sudo.ai.askpass` は `keyveil doctor` で確認します。`available` は実行ファイルの検出だけを示します。導入確認のために AI Sudo で管理操作は実行しないでください。
- AppImage の `keyveil export git-signing` には両形式が含まれます。承認された形式だけを適用し、`user.signingKey` に管理対象の OpenPGP 鍵のフィンガープリントか登録済みの SSH 鍵名を指定します。対象の作業ツリーで `git.signing` が `configured` か、`git.signing.scope` が意図した設定元か確認します。
- SSH 接続は `keyveil-ssh 別名`、専用 agent への鍵の登録は `keyveil-ssh-add 鍵名` を使います。[別名と鍵名](../docs/phase-5-credentials/credentials.md#ssh-の応答先)は管理者が登録したものを指定してください。普段の `ssh` で対話ログインする場合は [SSH プラグイン](../plugin/README.md#有効化と解除)を選べます。
- Git HTTPS は `keyveil::https://git.example.org/team/project.git` のように登録 URL の前に `keyveil::` を付けます。ポートとパスを含めて完全一致が必要です。未登録の URL やリダイレクトは拒否されます。

`gpg.pinentry`、`ssh.askpass`、`git.askpass` の `unmanaged` はデスクトップに Keyveil の専用ヘルパーを直接指定した状態です。`pinentry-program`、`SSH_ASKPASS`、`GIT_ASKPASS`、Git の `core.askPass` で該当する指定を元に戻します。Pinentry を戻した場合は `gpgconf --reload gpg-agent` で再読込し、端末と対象アプリを開き直してください。

利用者の立ち会いで、選んだ機能の通常操作と、入力画面での Esc による取消を確認してください。署名は一時リポジトリ、接続は利用者が指定した検証先を使ってください。キャッシュで入力が省略されたら未確認とし、無断で消去しないでください。元に戻す場合は先に認証先の設定を復元して再読込し、元の経路で確認してから Keyveil を停止してください。

### OpenPGP と SSH のタッチ待ち表示

YubiKey で OpenPGP 署名のたびにタッチを求める場合は、`ykman openpgp info` で[署名スロットのタッチ設定](https://docs.yubico.com/software/yubikey/tools/ykman/OpenPGP_Commands.html)を確認してください。この設定は Keyveil 以外からの署名にも適用されます。対象の鍵や現在の設定を特定できなければ変更を保留してください。

- Off または Cached なら、利用者の同意を得て `ykman openpgp keys set-touch sig on` を実行します。管理 PIN は利用者が端末に直接入力し、`ykman openpgp info` で署名スロットが On になったことを確認してください。
- On と Fixed はすでに毎回タッチが必要です。Cached-Fixed はタッチが 15 秒間有効で、毎回の要求には変更できません。いずれも設定を変えません。
- 試験中だけ変更した場合は、終了後に元の設定に応じて `ykman openpgp keys set-touch sig off` または `ykman openpgp keys set-touch sig cached` を実行し、復元を確認してください。

カードのタッチ設定と待機通知は個別に確認します。

- OpenPGP の待機は [yubikey-touch-detector](https://github.com/max-baz/yubikey-touch-detector#detecting-gpg-operations) から推定します。検出器は agent の通信を仲介するため、無断で導入・起動しないでください。デスクトップの検出器だけで専用 UID の gpg-agent の操作まで検出できるとは限りません。
- 使用する場合は同じユーザーの `$XDG_RUNTIME_DIR/yubikey-touch-detector.socket` を確認し、Keyveil の `config.toml` の `[touch]` に `openpgp_detector = true` を設定します。`keyveil config check`、`keyveil reload` の順に実行し、利用者のカード操作時に表示と終了を確認します。設定の成功だけでは検出器への接続や実際のタッチを確認できません。
- SSH は専用サービスの OpenSSH が通知した場合に表示します。実機でのタッチ検証は別途必要です。

### 一般の sudo の設定と確認

#### YubiKey のタッチ待ち表示

通常の `sudo` でも、Keyveil が pam-u2f の待機ファイルを監視するとタッチ待ちを表示できます。`sudoAskpass` を有効にしても監視は始まりません。

1. [待機ファイルの条件](../docs/phase-3-daemon/daemon.md)を確認してください。本人所有の通常ファイルを使えます。root 所有の場合は、対象ユーザーの `/run/user/<UID>/pam-u2f-authpending` でグループ・その他に書き込み権限がない通常ファイルに限ります。ファイル自体がシンボリックリンクの場合は使えません。

2. 設定した監視対象が存在しないと `keyveild.service` が起動できません。次回ログイン時もサービス開始前に用意してください。本人所有のファイルを使える場合は、ユーザーの `systemd-tmpfiles-setup.service` が先に動くことを確認し、承認後に [user-tmpfiles.d](https://www.freedesktop.org/software/systemd/man/latest/tmpfiles.d.html) の `f` ルールを使えます。既存ファイルの所有者や権限は変えず、モードは新規作成時だけ適用します（例 `:0600`）。事前に用意できなければタッチ待ち表示だけを保留してください。

3. `${XDG_CONFIG_HOME:-$HOME/.config}/keyveil/config.toml` の管理元で、`[touch]` の `waiting_file` に変数を含まない絶対パスを指定します。[AppImage の設定例](distribution/config.toml)では該当行のコメントを外し、例の UID（1000）とパスを対象ユーザーの `id -u` と確認した監視先に合わせてください。

4. `keyveil config check` に成功したら、初回は常駐を開始し、稼働中なら `keyveil reload` を実行します。続いて `keyveil doctor` で `daemon` と `touch.waiting_file` が両方とも `available` であることを確認してください。

5. 次に利用者が端末で `sudo -v` を実行してタッチを求められたとき、待機中に表示され、待機終了で消えることを確認してください。次回ログイン後にもサービスの起動と監視を確認してください。

#### パスワード入力

上表の `sudoAskpass` または `SUDO_ASKPASS` を設定し、利用者が sudo を使う端末で `keyveil integrations` の `sudo.broker` が `socket`、`sudo.askpass` が `configured` になることを確認してください。`unset` なら端末の起動元に設定が反映されているか確認し、必要に応じて再ログインしてください。

利用者が `sudo -A -v` を実行し、パスワードを求められたらまず Esc で取り消し、再実行して入力を確認してください。`-A` を付けない通常の sudo は、エイリアスなどで追加しない限り端末で入力を受け付けます。タッチやキャッシュだけで認証が完了した場合、パスワード入力は未確認です。
