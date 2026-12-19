# Phase 3　常駐処理とタッチ通知

Unix ソケット、表示権管理、クライアント、systemd user service と Home Manager モジュールを実装した。[実装と制約](daemon.md)

実機で [ロック・解除時の通知終了と再送防止](../poc/p12-session-lock/implementation.md)、[YubiKey の選択要求とタッチ応答、通常 sudo の待機通知](../poc/p07-touch/implementation.md) を確認した。

隔離した D-Bus で[短時間のロックとスリープの失効](../poc/p12-session-lock/implementation.md)を確認。次は状態購読と設定の再読み込みを検証する。
