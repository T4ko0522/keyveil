# 認証の準備と連携

## 事前準備

選んだ機能だけを対象に、OS 別の手順で不足するツールを導入してください。既存の認証先や署名方式はこの段階で変更しません。秘密鍵の新規作成やデバイスへの登録が必要なら、利用者の鍵管理方針を確認し、未準備の機能として切り分けてください。

### sudo

一般のパスワード入力には sudo を用意し、利用者が端末で `sudo -v` を実行できることを確認してください。認証のキャッシュがある場合、入力の確認は保留してください。

AI Sudo を使う場合は、[追加の前提](../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)に従い、制御端末、cgroup v2、procfs、systemd ユーザーマネージャーを確認してください。導入のために sudoers を緩和したり、PAM を書き換えたりしないでください。

ローカルの AI Sudo と nh プラグインでは、sudo がパスワードを要求したときだけ利用者が確認画面で入力します。通常の sudo 用の `sudoAskpass` は不要です。タッチ必須の環境では引き続きキーが必要です。

### GPG と Git 署名

GnuPG、gpg-agent、現在の環境で使える Pinentry を用意してください。`gpgconf --launch gpg-agent` で起動を確認し、`gpgconf --list-dirs homedir` が示す場所で既存の [Pinentry 指定](https://www.gnupg.org/documentation/manuals/gnupg/Agent-Options.html)を確認してください。未指定なら既定のプログラムが使えるか確認してください。

Git 署名には Git も必要です。対象リポジトリで `git config --show-origin --get` に続けて `gpg.format`、`gpg.openpgp.program`、`gpg.program`、`gpg.ssh.program`、`user.signingkey` を個別に調べてください。OpenPGP を使う場合は `gpg --list-secret-keys` で署名可能な鍵の有無を確認してください。SSH 署名を OpenPGP に切り替えたり、自動署名を有効にしたりしないでください。

### Git HTTPS と SSH

- Git HTTPS では Git と既存の credential helper、[AskPass の優先順位](https://git-scm.com/docs/gitcredentials)を確認してください。保存済みの資格情報は取り出さないでください。SSH 用の AskPass が Git にも使われる場合があります。
- SSH では既存の接続先と鍵の管理方法を確認してください。管理する接続先の別名と確認済みのホスト鍵、保護された保管先で使う鍵名を決めます。デスクトップの agent や秘密鍵の自動移行は行いません。

### YubiKey を使う場合

用途を確認し、対象ユーザーの権限で検出を試してください。必要に応じて YubiKey Manager CLI の `ykman list` で確認し、認識しなければ OS のデバイスアクセス規則と選択したインターフェースを調べてください。デバイス全体への書き込み権限は付与しないでください。

- OpenPGP では `gpg --card-status` でカードを確認してください。認識できない場合は scdaemon と既存のスマートカードサービスの構成を確認してください。
- sudo のタッチ認証では管理者に [pam-u2f](https://developers.yubico.com/pam-u2f/) の有効化、本人の登録、予備の認証経路を確認してください。未設定なら[管理者の判断](../docs/adr/0002-host-integration.md)に分けてください。タッチ待ちを表示する場合は、sudo の PAM 設定と実際の認証時の動作から、pam-u2f が開閉する待機ファイルの絶対パスを特定してください。USB 検出だけでは認証やタッチ待機を確認できません。

## 導入後の切り替え

進行中の処理を終了し、[NixOS](distribution/nixos.md#認可サービスの設定) または [AppImage](distribution/appimage.md#認可サービスの設定) で導入した認可サービスと `keyveil integrations` の結果を照合してください。利用する認可先が `unavailable` の場合は、既存の認証設定を維持してください。

AppImage では `~/.local/bin` の同じ版の `Keyveil.AppImage` に、使うクライアント名でシンボリックリンクを追加します。AI Sudo と通常の sudo には、認可サービスと一緒に配置した次表の実行ファイルを使います。

| 機能 | 対象のソケット | [Home Manager](../docs/phase-6-desktop/desktop.md#home-manager-の個別設定) | AppImage |
| --- | --- | --- | --- |
| AI Sudo | `sudo.ai.broker` | システム側で `sudoBroker` を設定 | `/opt/keyveil/bin/keyveil sudo` を使用。ユーザーが展開した CLI は使用不可 |
| 通常の sudo | `sudo.broker` | `sudoAskpass` | `SUDO_ASKPASS=/opt/keyveil/bin/keyveil-sudo-askpass` をエクスポート |
| GPG 署名・復号 | `gpg.broker` | `pinentry` で GnuPG を導入 | `keyveil-gpg` |
| Git 署名 | `gpg.broker` または `ssh.broker` | `gitSigning` | `keyveil-gpg` と `keyveil-ssh-keygen` を用意し、[`keyveil export git-signing`](../docs/phase-6-desktop/desktop.md#home-manager-を使わない場合) の出力を確認して適用 |
| Git HTTPS | `git.broker` | [全 HTTPS URL を切り替える](../docs/phase-6-desktop/desktop.md#git-https-の認証先)場合だけ `gitAskpass` | `git-remote-keyveil` |
| SSH | `ssh.broker` | `sshAskpass` | `keyveil-ssh`、`keyveil-ssh-add` |

導入確認のために AI Sudo で管理操作は実行しないでください。署名には管理対象の OpenPGP 鍵または登録した SSH 鍵名を指定してください。SSH の接続には[登録した別名](../docs/phase-5-credentials/credentials.md#ssh-の応答先)を使い、Git HTTPS を個別に切り替えるには登録済み URL に `keyveil::` を付けてください。

以前にデスクトップの `pinentry-program`、`SSH_ASKPASS`、`GIT_ASKPASS` に Keyveil のヘルパーを直接設定した場合は、切り替え前の値を復元してください。Pinentry を戻した場合は `gpgconf --reload gpg-agent` で再読込し、端末と対象アプリを開き直してください。

利用者の立ち会いで、選んだ機能の通常操作と、入力画面での Esc による取消を確認してください。署名は一時リポジトリ、接続は利用者が指定した検証先を使ってください。キャッシュで入力が省略されたら未確認とし、無断で消去しないでください。元に戻す場合は先に認証先の設定を復元して再読込し、元の経路で確認してから Keyveil を停止してください。

### OpenPGP と SSH のタッチ待ち表示

YubiKey で OpenPGP 署名のたびにタッチを求める場合は、`ykman openpgp keys info sig` で[署名スロットのタッチ設定](https://docs.yubico.com/software/yubikey/tools/ykman/OpenPGP_Commands.html)を確認してください。この設定は Keyveil 以外からの署名にも適用されます。

- Off または Cached なら、利用者の同意を得て `ykman openpgp keys set-touch sig on` を実行します。管理 PIN は利用者が端末に直接入力し、`ykman openpgp keys info sig` で On を確認してください。
- On と Fixed はすでに毎回タッチが必要です。Cached-Fixed はタッチが 15 秒間有効で、毎回の要求には変更できません。いずれも設定を変えません。
- 試験中だけ変更した場合は、終了後に元の設定に応じて `ykman openpgp keys set-touch sig off` または `ykman openpgp keys set-touch sig cached` を実行し、復元を確認してください。

待機通知は次の手順で有効にします。

- OpenPGP は [yubikey-touch-detector](https://github.com/max-baz/yubikey-touch-detector#detecting-gpg-operations) のサービスまたはソケットが有効な環境で使えます。検出器は gpg-agent や ssh-agent の通信を仲介する場合があるため、無断で導入・起動しないでください。Keyveil の `config.toml` の `[touch]` に `openpgp_detector = true` を設定し、`keyveil config check` の後に `keyveil reload` を実行してください。両コマンドの成功だけでは検出器への接続を確認できません。次に利用者がカードで署名・復号するときに表示と終了を確認してください。待機は推定のため、タッチ不要の処理でも表示されることがあります。
- SSH は専用サービスの OpenSSH が通知した場合に表示します。実機でのタッチ検証は別途必要です。

### 一般の sudo の設定と確認

#### YubiKey のタッチ待ち表示

通常の `sudo` でも、Keyveil が pam-u2f の待機ファイルを監視するとタッチ待ちを表示できます。`sudoAskpass` を有効にしても監視は始まりません。

1. [待機ファイルの条件](../docs/phase-3-daemon/daemon.md)を確認してください。本人所有の通常ファイルを使えます。root 所有の場合は、対象ユーザーの `/run/user/<UID>/pam-u2f-authpending` でグループ・その他に書き込み権限がない通常ファイルに限ります。

2. 監視対象が存在しないと `keyveild.service` が起動できません。初回の sudo でファイルが作られる環境では、次回ログイン時もサービス開始前に用意できるようにしてください。たとえば本人所有のファイルを使える場合は、ユーザーの `systemd-tmpfiles-setup.service` が先に動くことを確認し、承認後に `user-tmpfiles.d` の `f` ルールで未作成時だけファイルを作成します。既存ファイルの所有者や権限は変えず、事前に用意できない場合はタッチ待ち表示だけを保留してください。

3. `$XDG_CONFIG_HOME/keyveil/config.toml`（通常は `~/.config/keyveil/config.toml`）の管理元で、既存の設定を残して次の項目を追加・更新してください。例は UID が 1000 の場合です。対象ユーザーの `id -u` と確認済みのパスに合わせ、変数を含まない絶対パスを記入してください。

   ```toml
   [touch]
   waiting_file = "/run/user/1000/pam-u2f-authpending"
   ```

4. `keyveil config check`、`keyveil reload` の順に実行し、成功後に `keyveil doctor` で `daemon` と `touch.waiting_file` が両方とも `available` であることを確認してください。

5. 次に利用者が端末で `sudo -v` を実行してタッチを求められたとき、待機中に表示され、待機終了で消えることを確認してください。次回ログイン後にもサービスの起動と監視を確認してください。

#### パスワード入力

上表の `sudoAskpass` または `SUDO_ASKPASS` を設定し、利用者が sudo を使う端末で `keyveil integrations` の `sudo.broker` が `socket`、`sudo.askpass` が `configured` になることを確認してください。`unset` なら端末の起動元に設定が反映されているか確認し、必要に応じて再ログインしてください。

利用者が `sudo -A -v` を実行し、パスワードを求められたときに Keyveil で入力・取消を確認してください。通常の `sudo` は端末で入力を受け付けます。タッチだけで認証が完了した場合、パスワード入力は未確認です。
