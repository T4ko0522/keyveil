# Pinentry と SSH

- [x] 模擬 Assuan 会話で再入力・残り 1 回の停止・取消を検証する。
- [x] SSH AskPass の入力・確認・通知の応答を分ける。
- [x] 表示権と Rune の入力画面を接続し、失効時の入力破棄を検証する。
- [x] GPG 復号と OpenSSH の鍵読み込みで入力・省略・取消を試す。
- [ ] Git CLI ・ Lazygit の署名と SSH 接続で入力・省略・取消を試す。

## 表示権の検証

Rune Runtime で入力欄の Enter、確認ボタン、折りたたみと取消を検証した。Unix ソケットの模擬応答で待機・失効・切断を確認し、表示終了時に `FinishInteraction` で有効な表示権を返却できた場合だけ回答を渡す。実機のロック検出と残り回数取得は未検証。

## 認証元との接続

2026-12-20、隔離した Sway 1.12 と専用の keyveild で検証。一時ディレクトリの gpg-agent に `keyveil-pinentry` を指定し、[未対応コマンドへの応答](https://github.com/T4ko0522/keyveil/issues/21)を修正後、試験データの復号とキャッシュによる再復号、入力中の Esc による取消、確認画面の OK 応答を確認した。

試験プロセスだけで `SSH_ASKPASS` に `keyveil-ssh-askpass` を指定。暗号化した一時鍵を `ssh-keygen -y` で読み込み、Esc では読み込みに失敗した。`ssh-add` で専用エージェントに登録し、AskPass を無効にして `ssh-add -T` の署名・検証に成功した。

一時リポジトリで `git tag -s` を実行し、SSH と OpenPGP の署名をタグ内で確認した。OpenPGP は[初回に取消](https://github.com/T4ko0522/keyveil/issues/22)となり再試行で成功。原因は未特定。

## 完了条件

仕様の段階 2 を満たし、別要求への秘密の転送や再送が起きない。

## 技術検証からの提言

[P10](../poc/p10-secret-input/summary.md) の入力はアダプター内で要求ごとに生成する。応答先への書き込み後は即座に破棄し、失効後の再送を禁止する。[P11](../poc/p11-pinentry/summary.md) のカウンターにはキー・要求・ PIN 種別と鮮度の確認が必要。確認できない値は不明として扱う。AskPass の確認は終了状態だけを返す。ロック検出の遅延が残るため、既存の認証経路を維持する。
