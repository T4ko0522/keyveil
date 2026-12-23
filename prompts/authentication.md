# 認証の準備と連携

## 事前準備

選んだ機能だけを対象に、OS 別の手順で不足するツールを導入してください。既存の認証先や署名方式はこの段階で変更しません。秘密鍵の新規作成やデバイスへの登録が必要なら、利用者の鍵管理方針を確認し、未準備の機能として切り分けてください。

### sudo

一般のパスワード入力には sudo を用意し、利用者が端末で `sudo -v` を実行できることを確認してください。認証のキャッシュがある場合、入力の確認は保留してください。

AI Sudo を使う場合は、[追加の前提](../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)に従い、制御端末、cgroup v2、procfs、systemd ユーザーマネージャーを確認してください。パスワード入力が必要な構成では AI Sudo の認証は完了しません。導入のために sudoers を緩和したり、PAM を書き換えたりしないでください。

### GPG と Git 署名

GnuPG、gpg-agent、現在の環境で使える Pinentry を用意してください。`gpgconf --launch gpg-agent` で起動を確認し、`gpgconf --list-dirs homedir` が示す場所で既存の [Pinentry 指定](https://www.gnupg.org/documentation/manuals/gnupg/Agent-Options.html)を確認してください。未指定なら既定のプログラムが使えるか確認してください。

Git 署名には Git も必要です。対象リポジトリで `git config --show-origin --get` に続けて `gpg.format`、`gpg.openpgp.program`、`gpg.program`、`user.signingkey` を個別に調べてください。OpenPGP を使う場合は `gpg --list-secret-keys` で署名可能な鍵の有無を確認してください。SSH 署名を OpenPGP に切り替えたり、自動署名を有効にしたりしないでください。

### Git HTTPS と SSH

- Git HTTPS では Git と既存の credential helper、[AskPass の優先順位](https://git-scm.com/docs/gitcredentials)を確認してください。保存済みの資格情報は取り出さないでください。SSH 用の AskPass が Git にも使われる場合があります。
- SSH では OpenSSH クライアントを用意してください。鍵の保持を希望する場合だけ [ssh-add](https://man.openbsd.org/ssh-add) の `-l` でエージェントへの接続を確認してください。鍵が空の状態と接続不能を区別し、既存のエージェントがあれば再利用してください。未起動ならデスクトップの SSH エージェントを有効にするか、現在の端末だけで `ssh-agent "$SHELL"` を起動し、必要な鍵だけを利用者が `ssh-add` で登録してください。後者はシェルの終了で停止します。

### YubiKey を使う場合

用途を確認し、対象ユーザーの権限で検出を試してください。必要に応じて YubiKey Manager CLI の `ykman list` で確認し、認識しなければ OS のデバイスアクセス規則と選択したインターフェースを調べてください。デバイス全体への書き込み権限は付与しないでください。

- OpenPGP では `gpg --card-status` でカードを確認してください。認識できない場合は scdaemon と既存のスマートカードサービスの構成を確認してください。
- sudo のタッチ認証では管理者に [pam-u2f](https://developers.yubico.com/pam-u2f/) の有効化、本人の登録、予備の認証経路を確認してください。未設定なら[管理者の判断](../docs/adr/0002-host-integration.md)に分けてください。USB 検出だけでは認証やタッチ待機を確認できません。

## 導入後の切り替え

処理中の要求がないことを確認してください。NixOS では対象ユーザーの [Home Manager の個別設定](../docs/phase-6-desktop/desktop.md#home-manager-の個別設定)を使ってください。AppImage では配布元が提供する永続的な実行パスを確認し、該当するヘルパーがない連携は保留してください。

| 機能 | Home Manager の services.keyveil 配下 | AppImage で設定する呼び出し先 |
| --- | --- | --- |
| [sudo -A](https://man7.org/linux/man-pages/man8/sudo.8.html) | `sudoAskpass` | `SUDO_ASKPASS` に `keyveil-sudo-askpass` |
| GPG 入力 | `pinentry` | gpg-agent の `pinentry-program` に `keyveil-pinentry` |
| Git OpenPGP 署名 | `gitSigning` | `gpg.openpgp.program` に `keyveil-gpg` |
| Git HTTPS | `gitAskpass` | `GIT_ASKPASS` に `keyveil-git-askpass` |
| SSH | `sshAskpass` | `SSH_ASKPASS` に `keyveil-ssh-askpass`、`SSH_ASKPASS_REQUIRE` に `prefer` |

環境変数は対象アプリの起動元に反映し、開き直して確認してください。Pinentry を変更した場合は `gpgconf --reload gpg-agent` で再読込してください。AI Sudo は一般の AskPass とは別に扱い、導入確認のために管理コマンドを実行しないでください。

利用者の立ち会いで、選んだ機能の通常操作と Esc による取消を確認してください。署名は一時リポジトリ、接続は利用者が指定した検証先を使ってください。キャッシュで入力が省略されたら未確認とし、無断で消去しないでください。元に戻す場合は先に認証先の設定を復元して再読込し、元の経路で確認してから Keyveil を停止してください。
