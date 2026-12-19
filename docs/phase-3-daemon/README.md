# Phase 3　常駐処理とタッチ通知

Unix ソケット、表示権管理、クライアント、systemd user service と Home Manager モジュールを実装。限定テスト 10 件が成功。試験ファイルと模擬 loginctl でタッチ待機とロックを検証した。実機のタッチ検出と logind のイベント順序は未検証。

- [実装と制約](daemon.md)

実機の logind と Niri で試験ファイルによる通知の表示・終了を確認した。次は実認証の待機元とロック時の失効を確認する。

実デーモンと模擬ロックで [通知子の終了と再送防止](../poc/p12-session-lock/implementation.md) を確認した。実機での待機元は [P07](../poc/p07-touch/implementation.md) を参照。
