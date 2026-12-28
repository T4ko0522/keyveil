# P19　管理下の gpg-agent と依頼元

隔離 VM で署名と復号の両方に、実行中の GPG が専用の状態出力へ通知する Pinentry の PID を使えることを確認した。Pinentry 側からも systemd の管理する agent の PID、実行ファイル、Assuan の両パイプを確認できた。

この識別には agent のソケットを専用 UID に制限し、GPG の起動と状態出力を同じサービスで管理する必要がある。`OPTION owner` は認可に使わない。本体との統合試験では Keyveil の入力画面、署名・復号、キャッシュ、取消・切断・ロックによる失効を確認した。タッチ検出器は模擬で、実カードは使用していない。

[手順と観測結果](implementation.md)
