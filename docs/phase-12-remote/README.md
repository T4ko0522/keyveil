# Phase 12　MCP と SSH 先の AI Sudo

[標準入力終了時の応答欠落 #95](https://github.com/T4ko0522/keyveil/issues/95) と[受付履歴の失敗時の結果 #91](https://github.com/T4ko0522/keyveil/issues/91) を修正。実 MCP で入力切断直後の応答、出力が停止した場合の取消、受付失敗と worker 通信断の区別を確認した。

[MCP の履歴ロック待ち #91](https://github.com/T4ko0522/keyveil/issues/91) を修正。実 MCP で受付・終了のロック待ち中に、明示取消で次の要求に復帰し、入力切断で終了することを確認した。

[承認後の UI 遅延による取消 #81](https://github.com/T4ko0522/keyveil/issues/81) を修正。接続元が UI 応答を待つ間も表示権と接続先の終了を監視する。[隔離 VM](remote.md#ssh-本体の検証)で監視自体が遅れる場合を含む 5 条件を 2 回試し、すべて正常終了した。

[SSH 先の AI Sudo](remote.md#本体の使い方) を実 sudo と試験用 PAM で検証し、[隔離 VM の 12 要求](remote.md#ssh-本体の検証)が通過した。再認証・キャッシュ利用ともに接続元の許可が必要で、PAM 拒否時は未実行だった。画面からの取消と通信断の両方で試験用コマンドは完了前に停止した。一般のコマンドの停止は保証しない。

閉域の Claude Code で MCP の要求と拒否、隔離 VM で CLI と MCP の昇格と取消を確認した。SSH の固定操作では[接続ごとの承認](remote.md#接続ごとの承認)と実 PAM を組み合わせ、別の接続先・利用者への流用拒否と起動後の通信断を含む 10 条件が成功。
