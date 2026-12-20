# Pinentry と SSH

- [x] 模擬 Assuan 会話で再入力・残り 1 回の停止・取消を検証する。
- [x] SSH AskPass の入力・確認・通知の応答を分ける。
- [x] 表示権と Rune の入力画面を接続し、失効時の入力破棄を検証する。
- [x] GPG 復号と OpenSSH の鍵読み込みで入力・省略・取消を試す。
- [x] Git CLI ・ Lazygit の署名と SSH 接続で入力・省略・取消を試す。

## 表示権の検証

Rune Runtime で入力欄の Enter、確認ボタン、折りたたみと取消を検証した。Unix ソケットの模擬応答で待機・失効・切断を確認し、表示終了時に `FinishInteraction` で有効な表示権を返却できた場合だけ回答を渡す。実機のロック検出と残り回数取得は未検証。

## 認証元との接続

2026-12-20、隔離した Sway 1.12 と専用の keyveild で検証。一時ディレクトリの gpg-agent に `keyveil-pinentry` を指定し、[未対応コマンドへの応答](https://github.com/T4ko0522/keyveil/issues/21)を修正後、試験データの復号とキャッシュによる再復号、入力中の Esc による取消、確認画面の OK 応答を確認した。

試験プロセスだけで `SSH_ASKPASS` に `keyveil-ssh-askpass` を指定。暗号化した一時鍵を `ssh-keygen -y` で読み込み、Esc では読み込みに失敗した。`ssh-add` で専用エージェントに登録し、AskPass を無効にして `ssh-add -T` の署名・検証に成功した。

一時リポジトリで `git tag -s` を実行し、SSH と OpenPGP の署名をタグ内で確認した。

Lazygit 0.68.0 と Git CLI で OpenPGP 署名付きコミットを作成。初回入力と gpg-agent のキャッシュ利用時は `git verify-commit` が成功した。キャッシュを消して Esc で取り消すと HEAD は変わらず、変更はステージに残った。どちらも Pinentry の起動回数は順に 1 ・ 0 ・ 1 回。

OpenSSH 10.6p2 の専用 sshd をループバックに限定して起動。初回の入力と ssh-agent 利用時は接続先の固定コマンドが成功した。エージェントから鍵を外して Esc で取り消すと ssh は終了コード 255 を返し、コマンドは実行されなかった。AskPass の起動回数は順に 1 ・ 0 ・ 1 回。

## GPG 署名完了の表示

`keyveild` の起動中に `keyveil-gpg` 経由で署名すると、GPG が `SIG_CREATED` を返し正常終了したときだけ完了を表示する。Git では `git config --local gpg.openpgp.program keyveil-gpg` で有効にする。既存の GPG ラッパーを使う場合は `KEYVEIL_GPG_PROGRAM` にそのパスを指定する。

## 実機の OpenPGP カード

2026-12-20、専用の gpg-agent から開発環境の描画ライブラリを使えるようにし、実機の Niri 上で Keyveil の確認画面と PIN 入力を試した。一時リポジトリで `git tag -s` が成功し、`git verify-tag` で Git の設定と署名鍵の一致を確認した。カードの署名カウンターは 103 から 104 に増え、`gpg --card-status` で確認した PIN の残り試行回数は前後とも 3 回だった。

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
