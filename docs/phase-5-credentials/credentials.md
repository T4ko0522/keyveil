# Pinentry と SSH

- [x] 模擬 Assuan 会話で再入力・残り 1 回の停止・取消を検証する。
- [x] SSH AskPass の入力・確認・通知の応答を分ける。
- [x] 表示権と Rune の入力画面を接続し、失効時の入力破棄を検証する。
- [x] GPG 復号と OpenSSH の鍵読み込みで入力・省略・取消を試す。
- [x] Git CLI ・ Lazygit の署名と SSH 接続で入力・省略・取消を試す。

## 表示権の検証

Rune Runtime で入力欄の Enter、確認ボタン、折りたたみと取消を検証した。Unix ソケットの模擬応答で待機・失効・切断を確認し、表示終了時に `FinishInteraction` で有効な表示権を返却できた場合だけ回答を渡す。実カードの残り回数取得は未検証。

認証元が応答パイプの読み取り側を閉じると、表示待ちを取り消し、入力中なら回答を破棄する。模擬デーモンと実際のパイプを使い、表示権が有効でも回答を返さないこと、SSH の完了通知を閉じる前に応答の終端を受け取れることを確認した。

## 認証元との接続

2026-12-20、隔離した Sway 1.12 と専用の keyveild で検証。一時ディレクトリの gpg-agent に `keyveil-pinentry` を指定し、[未対応コマンドへの応答](https://github.com/T4ko0522/keyveil/issues/21)を修正後、試験データの復号とキャッシュによる再復号、入力中の Esc による取消、確認画面の OK 応答を確認した。

試験プロセスだけで `SSH_ASKPASS` に `keyveil-ssh-askpass` を指定。暗号化した一時鍵を `ssh-keygen -y` で読み込み、Esc では読み込みに失敗した。`ssh-add` で専用エージェントに登録し、AskPass を無効にして `ssh-add -T` の署名・検証に成功した。

一時リポジトリで `git tag -s` を実行し、SSH と OpenPGP の署名をタグ内で確認した。

Lazygit 0.68.0 と Git CLI で OpenPGP 署名付きコミットを作成。初回入力と gpg-agent のキャッシュ利用時は `git verify-commit` が成功した。キャッシュを消して Esc で取り消すと HEAD は変わらず、変更はステージに残った。どちらも Pinentry の起動回数は順に 1 ・ 0 ・ 1 回。

OpenSSH 10.6p2 の専用 sshd をループバックに限定して起動。初回の入力と ssh-agent 利用時は接続先の固定コマンドが成功した。エージェントから鍵を外して Esc で取り消すと ssh は終了コード 255 を返し、コマンドは実行されなかった。AskPass の起動回数は順に 1 ・ 0 ・ 1 回。

## GPG 署名完了の表示

`keyveild` の起動中に Git が `keyveil-gpg` の先頭引数に `--status-fd=2` を指定して署名すると、GPG が `SIG_CREATED` を返し正常終了したときだけ完了を表示する。先頭にこの指定がない検証などの呼び出しは、引数を変えずに GPG に渡す。Home Manager の [gitSigning](../phase-6-desktop/desktop.md) で配布版を指定する。リポジトリ固有の署名指定が優先されるため、移行前にその作業ツリーで `keyveil integrations` を確認する。既存の GPG ラッパーを使う場合は `KEYVEIL_GPG_PROGRAM` にそのパスを指定する。

## 実機の OpenPGP カード

2026-12-20、専用の gpg-agent から開発環境の描画ライブラリを使えるようにし、実機の Niri 上で Keyveil の確認画面と PIN 入力を試した。一時リポジトリで `git tag -s` が成功し、`git verify-tag` で Git の設定と署名鍵の一致を確認した。カードの署名カウンターは 103 から 104 に増え、`gpg --card-status` で確認した PIN の残り試行回数は前後とも 3 回だった。

## SSH のタッチ待機

OpenSSH が `keyveil-ssh-askpass` に `SSH_ASKPASS_PROMPT=none` で渡す通知のうち、[ユーザーの操作を求める署名](https://github.com/openssh/openssh-portable/blob/master/sshconnect2.c)の定型文とセキュリティキーの鍵種が一致した場合にタッチ待ちを表示する。鍵の指紋や接続先は表示しない。[通知の終了](https://github.com/openssh/openssh-portable/blob/master/readpass.c)を示す SIGTERM、親の終了、ロック、120 秒の期限で閉じる。通知を閉じても SSH には回答を返さない。

OpenSSH が端末に直接案内する場合は検出できない。[ssh-agent](https://github.com/openssh/openssh-portable/blob/master/ssh-agent.c) が署名する場合はエージェント自身が AskPass を呼べる必要がある。

## 実機の SSH 接続

`keyveil-ssh <接続先>` で接続すると、入力後に「接続中」を表示し、OpenSSH の認証後に「接続完了」へ切り替える。ssh-agent で入力が省略されると完了だけを表示する。通常の `ssh` で AskPass だけを指定した場合、完了表示は出ない。

`keyveil-ssh` はその接続で `PermitLocalCommand=yes` と専用の `LocalCommand` を指定する。既存の `LocalCommand` が必要な接続には通常の `ssh` を使う。

2026-12-20、Niri 上で暗号化した一時鍵とループバック専用の sshd を使い、`ssh` から直接 Keyveil を呼ぶ場合と、Keyveil 経由で `ssh-add` に鍵を登録した場合の両方で公開鍵認証に成功した。接続先の固定コマンドはいずれも終了コード 0 を返した。

直接接続の初回は約 2 分でタイムアウトし、2 回目は入力確定後に認証が失敗した。どちらも終了コードは 255。再試行では成功し、2 回目の失敗原因は特定できていない。

## 初回描画中の取消

[Pinentry #22](https://github.com/T4ko0522/keyveil/issues/22) と [SSH AskPass #23](https://github.com/T4ko0522/keyveil/issues/23) の共通処理では、最初の状態取得後、次の応答が 350 ms 以内に届かないと入力を取り消していた。修正後は同じ応答を待ちながら表示権と画面の終了を確認する。

Pinentry の旧版で表示権が有効なまま約 371 ms で取消を決める動作を再現した。修正後は通常のホームと空のホームで各 2 回、入力後に `git verify-tag` が成功した。キャッシュ利用時も検証に成功し、Esc ではタグが作られなかった。

空のホームで SSH AskPass を起動すると、旧版は約 1 秒後に終了し、修正版は 3 秒後の入力を受理した。ループバック接続でも入力・省略・取消を再確認した。

## 完了条件

仕様の段階 2 を満たし、別要求への秘密の転送や再送が起きない。

## 技術検証からの提言

[P10](../poc/p10-secret-input/summary.md) の入力はアダプター内で要求ごとに生成する。応答先への書き込み後は即座に破棄し、失効後の再送を禁止する。[P11](../poc/p11-pinentry/summary.md) のカウンターにはキー・要求・ PIN 種別と鮮度の確認が必要。確認できない値は不明として扱う。AskPass の確認は終了状態だけを返す。ロック検出の遅延が残るため、既存の認証経路を維持する。

## 実機のロックと応答先切断

Niri 上で専用の keyveild と Rust の試験用呼び出し元を使い、Pinentry の GETPIN と SSH AskPass を直接起動した。画面ロック時、Pinentry は取消応答を返し、SSH AskPass は終了コード 1 で終了した。どちらも入力値を返さず、解除後は idle でパネルの再表示はなかった。SSH では終了直後に daemon の locked を確認した。

ロックとは別に、起動から 6 秒後に応答パイプの読み取り側を閉じた。Pinentry は起動から 6.28 秒で終了した。SSH AskPass は初回に 12 秒で試験を打ち切り、更新後のバイナリでは 6.59 秒で終了した。

## PIN 残り回数の接続調査

本番の Pinentry はカウンターを供給せず、残り回数を不明として扱う。`run` の供給契約は GETPIN ごとに、要求番号・キー・ PIN 種別の一致と、その要求で確認した鮮度を必要とする。

[GnuPG の OpenPGP 実装](https://github.com/gpg/gnupg/blob/master/scd/app-openpgp.c) はカードの残り回数を取得して説明文を生成するが、その表示文を解析しても Keyveil の契約に必要な対象と鮮度を独立に確定できない。説明文の数値や、別経路の `gpg --card-status` の結果は接続しない。

供給元はカードを操作する scdaemon とし、同じ認証要求の gpg-agent を経由して Pinentry に渡す経路が必要になる。`get_remaining_tries` は OpenPGP の CHV Status Bytes（0x00C4）を読み、`build_enter_pin_prompt` は PIN 種別と残り回数を把握している。一方、[gpg-agent の Pinentry 呼び出し](https://github.com/gpg/gnupg/blob/master/agent/call-pinentry.c) の `SETKEYINFO` はキャッシュ識別用で、`GETPIN` に対象カード・ PIN 種別・取得時点を結び付けたカウンターは渡さない。現行の標準経路だけでは Keyveil の供給契約を満たせない。

上流側との接続に必要な条件は以下とする。

- カード選択と PIN 種別を確定した scdaemon が、その認証要求に対応する最新値を取得する。OpenPGP の通常 PIN と Admin PIN を区別する。
- gpg-agent は同じ GETPIN に要求識別子、カード識別子、PIN 種別、残り回数を関連付けて渡す。取得後に別の検証が行われたり、対象が変わったりした値は失効させる。
- 取消、再入力、RESET、切断後の値を再利用しない。未対応の供給元や照合不能な値は不明とする。

標準コマンドだけの会話では、説明・ PIN ラベル・エラー・キー情報に数値や識別子が含まれても不明を維持する試験を追加した。実カードの取得と表示は未実装・未検証。再開には上記の構造化情報を運ぶ上流側の契約が必要で、Keyveil 単独の実装では完了できない。
