# Pinentry と SSH

- [x] 模擬 Assuan 会話で再入力・残り 1 回の停止・取消を検証する。
- [x] SSH AskPass の入力・確認・通知の応答を分ける。
- [x] 表示権と Rune の入力画面を接続し、失効時の入力破棄を検証する。
- [x] GPG 復号と OpenSSH の鍵読み込みで入力・省略・取消を試す。
- [x] Git CLI ・ Lazygit の署名と SSH 接続で入力・省略・取消を試す。

以下の直接起動による検証には[認可移行](../adr/0004-broker-trust-boundary.md)前の記録を含む。現行の管理対象は [OpenPGP](#認証元との接続) と [SSH](#ssh-の応答先) の各サービスを通す。

## 表示権の検証

Rune Runtime で入力欄の Enter、確認ボタン、折りたたみと取消を検証した。入力・確認後はキーボードを解放し、`ContinueNotification` で同じ表示権を通知に切り替えてから回答を渡す。単独の入力・確認では回答の送信後に青いチェックで「完了」と表示する。実カードの残り回数取得は未検証。

認証元が応答パイプの読み取り側を閉じると、表示待ちを取り消し、入力中なら回答を破棄する。模擬デーモンと実際のパイプを使い、表示権が有効でも回答を返さないこと、SSH の完了通知を閉じる前に応答の終端を受け取れることを確認した。

## 認証元との接続

[ADR 0004](../adr/0004-broker-trust-boundary.md) の第 3 段階から、Pinentry は `keyveil-gpg` が依頼した署名・復号だけを扱う。鍵は `keyveil-gpg` 専用 UID の `/var/lib/keyveil-gpg` で管理する。デスクトップの鍵やキャッシュは共有しない。

NixOS では[カードへの接続と公開鍵の登録](../../prompts/distribution/nixos.md#yubikey-で-openpgp-署名する場合)を個別に指定できる。PC/SC を有効にすると、`keyveil-gpg-agent.service` だけに中継ソケットの補助グループを付け、サービス内の接続先をそのソケットに切り替える。Polkit が追加で許可するのは中継用の専用 UID `keyveil-gpg-pcsc` に対する `access_pcsc` と `access_card` だけ。エージェントと中継サービスはどちらも `NoNewPrivileges` を有効にする。

サービスは、管理下の GPG が専用の状態出力に通知した Pinentry の PID、専用ソケットの接続元、systemd が管理する agent の親子関係を照合する。Pinentry も両方の Assuan パイプと親の実行ファイルを確認する。応答は表示ごとに一度だけ元の接続へ返す。デスクトップには署名や復号結果と必要な進捗だけが届く。表示先の失効、ロック、依頼元の切断、期限切れで中止する。[隔離 VM での確認](../poc/p19-managed-agent/implementation.md#本体との統合)を参照。

## SSH の応答先

[AppImage](../../prompts/distribution/appimage.md#認可サービスの設定) では管理者の導入設定に鍵名と接続先を登録する。NixOS では `services.keyveil.credentialBroker.ssh.enable` を有効にし、`keys` に鍵名、`destinations.<別名>` に `host`、`user`、`port`（既定 22）と任意の `identity`（鍵名）を登録する。専用 UID `keyveil-ssh` が読める `/var/lib/keyveil-ssh/known_hosts` に確認済みのホスト鍵を、同じディレクトリの `keys/<鍵名>` と `keys/<鍵名>.pub` に鍵ペアを別途配置する。秘密鍵は Nix ストアに入れない。ホスト鍵の自動登録、デスクトップの SSH 設定と agent の共有、転送は行わない。

- 接続は `keyveil-ssh [-t|-T] [-l ユーザー] [-p ポート] [ユーザー@]別名`。ユーザーとポートの指定は登録内容との一致を求める。対話接続は手元の端末サイズの変更に追従する。`-T` で端末を割り当てない場合は対象外。
- 鍵の登録・確認・削除は `keyveil-ssh-add 鍵名`、`keyveil-ssh-add -T 鍵名`、`keyveil-ssh-add -d 鍵名`。Git の SSH 署名には `gpg.ssh.program` に `keyveil-ssh-keygen`、`user.signingKey` に登録した鍵名を指定する。

サービスは操作ごとに OpenSSH の子プロセスと非公開の接続元を照合する。AskPass も応答直前に親の実行ファイルと読み取りパイプを再確認する。デスクトップからの直接呼び出しには応答しない。認証後の専用 `LocalCommand` を確認すると入力経路を閉じ、接続完了を通知する。署名完了は `ssh-keygen` が正常終了した場合に限る。

[隔離 VM の試験](../../poc/agent/src/bin/managed/ssh.rs)でループバックの sshd への初回接続と取消、公開鍵の導出、鍵登録と再接続、登録解除、Git の署名と検証を確認した。未登録の接続先、既知でないホスト鍵、登録中のロック・切断を拒否し、署名の取消後も HEAD が変わらなかった。

## 移行前の動作記録

2026-12-20、隔離した Sway 1.12 と専用の keyveild で検証。一時ディレクトリの gpg-agent に `keyveil-pinentry` を指定し、[未対応コマンドへの応答](https://github.com/T4ko0522/keyveil/issues/21)を修正後、試験データの復号とキャッシュによる再復号、入力中の Esc による取消、確認画面の OK 応答を確認した。

試験プロセスだけで `SSH_ASKPASS` に `keyveil-ssh-askpass` を指定。暗号化した一時鍵を `ssh-keygen -y` で読み込み、Esc では読み込みに失敗した。`ssh-add` で専用エージェントに登録し、AskPass を無効にして `ssh-add -T` の署名・検証に成功した。

一時リポジトリで `git tag -s` を実行し、SSH と OpenPGP の署名をタグ内で確認した。

Lazygit 0.68.0 と Git CLI で OpenPGP 署名付きコミットを作成。初回入力と gpg-agent のキャッシュ利用時は `git verify-commit` が成功した。キャッシュを消して Esc で取り消すと HEAD は変わらず、変更はステージに残った。どちらも Pinentry の起動回数は順に 1 ・ 0 ・ 1 回。

OpenSSH 10.6p2 の専用 sshd をループバックに限定して起動。初回の入力と ssh-agent 利用時は接続先の固定コマンドが成功した。エージェントから鍵を外して Esc で取り消すと ssh は終了コード 255 を返し、コマンドは実行されなかった。AskPass の起動回数は順に 1 ・ 0 ・ 1 回。

## GPG 署名完了の表示

Git では Home Manager の [`gitSigning.openpgp`](../phase-6-desktop/desktop.md#home-manager-の個別設定) を使い、署名鍵にはフィンガープリントを指定する。`keyveil-gpg` は `BEGIN_SIGNING`、`SIG_CREATED`、正常終了を確認して完了を表示する。署名・復号は管理サービスがなければ失敗する。`KEYVEIL_GPG_PROGRAM` が選べるのは公開鍵の一覧・署名検証・バージョン照会用の GPG だけ。

## 移行前の実機の OpenPGP カード

2026-12-20、専用の gpg-agent から開発環境の描画ライブラリを使えるようにし、実機の Niri 上で Keyveil の確認画面と PIN 入力を試した。一時リポジトリで `git tag -s` が成功し、`git verify-tag` で Git の設定と署名鍵の一致を確認した。カードの署名カウンターは 103 から 104 に増え、`gpg --card-status` で確認した PIN の残り試行回数は前後とも 3 回だった。

## 署名のタッチ待機

OpenPGP は `BEGIN_SIGNING` の後、[検出器から転送されたヒント](../phase-3-daemon/daemon.md#openpgp-のタッチ待機)で「タッチ待ちの可能性」を表示する。SSH は管理下の OpenSSH から来た `SSH_ASKPASS_PROMPT=none` の通知が、[ユーザーの操作を求める署名](https://github.com/openssh/openssh-portable/blob/master/sshconnect2.c)の定型文と鍵種に一致した場合に限り待機を表示する。タッチ案内と署名結果は[クライアント側の通知](../../crates/credentials/src/signing.rs)で扱い、専用 UID の入力画面とは分ける。通知の終了だけでは成功を表示しない。専用 UID での実カード操作は未検証。

## 移行前の実機の SSH 接続

2026-12-20、Niri 上で暗号化した一時鍵とループバック専用の sshd を使い、`ssh` から直接 Keyveil を呼ぶ場合と、Keyveil 経由で `ssh-add` に鍵を登録した場合の両方で公開鍵認証に成功した。接続先の固定コマンドはいずれも終了コード 0 を返した。

直接接続の初回は約 2 分でタイムアウトし、2 回目は入力確定後に認証が失敗した。どちらも終了コードは 255。再試行では成功し、2 回目の失敗原因は特定できていない。

## 初回描画中の取消

[Pinentry #22](https://github.com/T4ko0522/keyveil/issues/22) と [SSH AskPass #23](https://github.com/T4ko0522/keyveil/issues/23) の共通処理では、最初の状態取得後、次の応答が 350 ms 以内に届かないと入力を取り消していた。修正後は同じ応答を待ちながら表示権と画面の終了を確認する。

Pinentry の旧版で表示権が有効なまま約 371 ms で取消を決める動作を再現した。修正後は通常のホームと空のホームで各 2 回、入力後に `git verify-tag` が成功した。キャッシュ利用時も検証に成功し、Esc ではタグが作られなかった。

空のホームで SSH AskPass を起動すると、旧版は約 1 秒後に終了し、修正版は 3 秒後の入力を受理した。ループバック接続でも入力・省略・取消を再確認した。

## 完了条件

仕様の段階 2 を満たし、別要求への秘密の転送や再送が起きない。

## 技術検証からの提言

[P10](../poc/p10-secret-input/summary.md) の入力値は要求ごとに分ける。応答先への書き込み後は即座に破棄し、失効後の再送を禁止する。[P11](../poc/p11-pinentry/summary.md) のカウンターにはキー・要求・ PIN 種別と鮮度の確認が必要。確認できない値は不明として扱う。AskPass の確認は終了状態だけを返す。ロック検出の遅延が残るため、既存の認証経路を維持する。

## 実機のロックと応答先切断

Niri 上で専用の keyveild と Rust の試験用呼び出し元を使い、Pinentry の GETPIN と SSH AskPass を直接起動した。画面ロック時、Pinentry は取消応答を返し、SSH AskPass は終了コード 1 で終了した。どちらも入力値を返さず、解除後は idle でパネルの再表示はなかった。SSH では終了直後に daemon の locked を確認した。

ロックとは別に、起動から 6 秒後に応答パイプの読み取り側を閉じた。Pinentry は起動から 6.28 秒で終了した。SSH AskPass は初回に 12 秒で試験を打ち切り、更新後のバイナリでは 6.59 秒で終了した。

## PIN 残り回数の接続調査

[GnuPG 2.4.9 の通常 PIN](https://github.com/gpg/gnupg/blob/gnupg-2.4.9/scd/app-openpgp.c#L2579-L2588) と [管理者 PIN](https://github.com/gpg/gnupg/blob/gnupg-2.4.9/scd/app-openpgp.c#L2744-L2755) では、残り 3 回未満のときに説明文の末尾に回数が付く。Keyveil は `SETDESC` 末尾の「残された試行回数」または「Remaining attempts」の行を、入力欄の上に原文で表示する。案内が届かなければ回数を補わない。`keyveil preview --scene gpg-pin --at 1 --snap pin.png` で実カードを使わずに表示を確認できる。

この案内だけでは残り 1 回でも自動停止しない。[gpg-agent](https://github.com/gpg/gnupg/blob/gnupg-2.4.9/agent/call-pinentry.c#L1396-L1419) の `SETKEYINFO` はキャッシュ用で、認証対象と回数の対応を照合できない。自動停止には、scdaemon が取得した値と対象カード・ PIN 種別・要求番号を同じ `GETPIN` に結び付け、別の検証や対象変更で失効させる仕組みが必要になる。標準経路ではこの情報を取得できない。
