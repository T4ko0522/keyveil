# Phase 11　デスクトップ認証の拡張

[実行ファイルに `POSIX_FADV_DONTNEED` を指定した場合](../poc/p13-performance/implementation.md#pinentry-の実行ファイルの読み直し)は 30 件中 3 件で入力可能なフレームを観測できなかった。直後の再実行は全 30 件で観測できた。

[隔離 Sway での Pinentry 計測](../poc/p13-performance/implementation.md#cpu-競合時の-pinentry)で、CPU が競合すると表示権取得から初回提示までの時間が延びた。追加負荷なしでも初回提示に 1.77 秒かかった例があり、[原因を調査中](https://github.com/T4ko0522/keyveil/issues/97)。

GCR 4 用の[本体と Home Manager の個別設定](desktop-auth.md#導入と復旧)を実装。[登録直後の要求失敗 #77](https://github.com/T4ko0522/keyveil/issues/77)と[非空入力を空と判定する問題 #79](https://github.com/T4ko0522/keyveil/issues/79)を修正し、隔離 Sway で実キーリングの作成・解除・取消と登録交代を確認した。

[ロック後の再入力試験の時間切れ #80](https://github.com/T4ko0522/keyveil/issues/80)を受け、試験で画面の描画を待つようにした。再開後の最終確認を含め、変更後は 6 要求を 3 回完走した。

PoC の実 UI と表示権を接続。両 GCR で入力・再入力・ロック後の破棄を確認した。[終了異常 #76](https://github.com/T4ko0522/keyveil/issues/76)を再現し、ワーカー回収とイベントへの同期を修正した後は GCR 3 の 3 回連続、計 15 会話が正常終了した。[手順と検証範囲](../poc/p16-desktop-agents/implementation.md#gcr-と実-ui-の結合)を参照。

単一モードの[待機再開問題 #60](https://github.com/T4ko0522/keyveil/issues/60)を避けるため、複数モードで要求を分離した。Pinentry の区間計測から事前起動は見送った。

[#60 の製品回帰試験](../../poc/desktop/tests/keyring_product/queued_disconnect.rs)を追加。隔離 Sway と専用バスで先行画面の描画と後続の待機数 1 を確認してから先行プロセスを終了した。3 回の試験で表示権は 20〜40 ms で後続に移り、要求を作り直さずにパスワード入力 6 件と確認 3 件が完了した。

[後続要求の自動入力](../poc/p16-desktop-agents/implementation.md#待機要求の昇格後の自動入力)がフォーカス反映より先に送られると時間切れになる。試験で入力欄の描画を確認してから送るよう変更し、同じ遅延条件で 9 要求が完了した。過去 2 試行のフォーカス状態は記録がない。
