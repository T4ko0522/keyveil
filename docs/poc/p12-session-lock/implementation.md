# P12　ロックの模擬検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon --lib lock_never_reactivates_request` を実行。管理状態のロック、ロック中の受付拒否、解除後の失効維持を確認した。実画面のロックやログアウトは行っていない。

次は logind とロッカーの通知順序、サスペンド、UI の秘密破棄、切断後の再送防止を実機で確認する。[結論と制約](summary.md)

`nix develop -c cargo run --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin session -- /絶対パス/keyveild /絶対パス/keyveil` を開発用バイナリで実行した。一時 HOME と PATH の Rust 製 loginctl を利用。実際の daemon がロック・非アクティブで失効し、解除後は再送せず新しい要求だけを受け付けた。終了後に試験プロセスを回収した。PATH を設定する配布用ラッパーはこの検証に使わない。

同じ session PoC に Rust 製の通知子を追加した。試験ファイルを開いたまま模擬ロックすると標準入力が EOF になり、子の終了と回収を確認した。解除後も通知は再開せず、開き直したときだけ新しい子が起動し、閉じると終了した。実際の画面ロックと Rune の描画はこの検証に含まない。

別途、Xvfb 内の Niri 26.04 で実際の keyveild と keyveil notify を使用し、loginctl の応答だけを Rust で模擬した。試験ファイルの開放前にロックで Rune のレイヤーが消え、解除後 2.5 秒間の観測では再表示されなかった。ファイルを開き直すと再表示され、閉じると消えた。

2026-12-19、Niri の実セッションで試験ファイルを開いたままロック・解除した。約 110 ms の待ちを挟んで logind、ScreenSaver、通知子を順に照会した。LockedHint が有効になった最初の観測から約 350 ms 後に ScreenSaver が有効となり、約 690 ms 後の観測では LockedHint が解除され通知子が終了していた。約 810 ms 後に ScreenSaver の解除を観測。解除後 3 秒間は再通知されず、新しい開閉では通知子が起動・終了した。観測は 1 回で、画面が実際に隠れた時刻や通知終了と解除の厳密な前後は判定できない。

隔離した dbus-daemon 上で Rust 製の logind から LockedHint の有効・無効を連続送信した。loginctl が常に未ロックを返す条件で旧版は 4 秒経過しても失効せず、変更後は既存要求が失効した。PrepareForSleep の開始から 1.25 秒間は新規要求を拒否し、復帰通知後に新規要求を受け付けた。実機のロックやスリープは行っていない。
