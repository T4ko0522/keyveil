# Phase 6　デスクトップ統合

Home Manager に `inputs.keyveil.homeManagerModules.default` を読み込み、`services.keyveil.enable = true;` で常駐処理を有効にする。認証連携は [個別設定](desktop.md) から選ぶ。

配布用 unit と Git 署名・ Pinentry ・ SSH の個別設定を Home Manager の評価で確認した。診断を実装し、[実機への適用](../adr/0002-host-integration.md) は保留した。

Home Manager でサービスと Git ・ sudo の設定の全 8 通りを評価し、無効時に既存設定が維持されることも確認した。一時ソケットで両経路の表示待ち中に応答先が切断されると要求が終了し、表示拒否時に `git credential fill` が認証情報を返さないことを確認した。両方の AskPass について、[隔離 Sway での入力・取消・復旧](desktop.md#askpass-の隔離検証)を確認した。実機の認証元との連携は未検証。

- [作業項目と完了条件](desktop.md)
- [関連する製品仕様](../../spec.md)

## 追加機能の実装計画

- [Phase 2 表示・操作と秘密入力の補助](../phase-2-overlay/overlay.md#追加の実装計画)
- [Phase 3 状態購読・抜き忘れ通知・設定管理](../phase-3-daemon/daemon.md#追加の実装計画)
- [Phase 4 AI Sudo ・実行前プレビュー・履歴集計](../phase-4-agent-sudo/agent-sudo.md#追加の実装計画)
- [Phase 6 デスクトップ連携と診断](desktop.md#状態連携と操作支援)

隔離したセッション D-Bus で初回取得、変更通知、再接続、書き込みと操作の拒否を確認した。Waybar と Quickshell では実 CLI と模擬ソケットを使い、仮想画面で初回表示、状態の変化、再接続後の復帰を確認した。

[追加認証の PoC](../poc/p16-desktop-agents/summary.md) で、実 Polkit の登録競合と systemd のシステム全体向け要求を隔離検証した。使い捨て VM では一般ユーザー 2 人の認証成功と別ユーザーのパスワードの拒否を確認した。

Polkit と systemd のユーザー向け Password Agent の本体統合に着手。認証元の取消と接続断を表示待ちから応答確定まで監視し、隔離環境で検証する。

表示待ちの切断と応答確定時の取消を含む表示関連 17 件、Home Manager の設定評価 5 件が成功。Polkit の認証元消失と複数候補からの選択時に、取消後も処理が続かないことを確認する。

systemd のユーザー要求を本体に接続し、[表示待ちでの取消と次の要求への復帰](../poc/p16-desktop-agents/implementation.md#本体の-systemd-ユーザー要求)を確認した。システム全体向けの権限を付与せず、表示条件を満たせない Silent 要求は対象外とした。

Polkit の登録、UID 選択、認証会話と取消を実装。隔離 D-Bus を含む 4 件が成功し、送信元と cookie の照合を確認した。認証元の消失時は要求を失効させ、候補選択を取り消すと要求全体を終了する。Keyveil の画面と実 PAM を通した認証は未検証。

[起動済みの Authority に登録できない問題 #44](https://github.com/T4ko0522/keyveil/issues/44) を修正。所有者がいない場合に限って起動を要求する。[専用バスで登録と認証元消失時の終了](../poc/p16-desktop-agents/implementation.md#本体の-polkit-登録と認証元の終了)を確認した。
