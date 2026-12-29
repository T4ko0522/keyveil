# 認証会話とタッチ通知

## Polkit の認証会話

- [x] [既存のコールバック](../../crates/credentials/src/bin/polkit_agent/native.rs) で、`show-info` と `show-error` を表示の更新として扱う。確認待ちで次のイベントを止めず、同じ表示権で `request` に進む。UID の選択と送信元・ cookie の照合は維持する。
- [x] `request` の `echo_on` を入力欄に反映し、新しい質問で古い案内と入力値を消す。応答送信後も `completed` まで認証結果を確定しない。

完了条件は、案内だけで終わる会話、タッチ案内から入力への切替、エラー後の再要求を模擬し、回答が必要なときだけ入力欄が現れること。取消・ロック・認証元消失後に応答しないこと。

参考 [Polkit のシグナル](https://www.freedesktop.org/software/polkit/docs/latest/PolkitAgentSession.html)、Psst の [会話の駆動](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/polkit-agent/src/main.rs#L139-L182)と [表示の更新](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/ui/src/conversation.rs#L83-L117)、bb-auth の [古い案内を消すテスト](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/tests/test_session_info.cpp#L43-L77)。

## Pinentry の再入力と情報表示

- [x] [Assuan の処理](../../crates/credentials/src/pinentry.rs) に `SETREPEATERROR` と `SETREPEAT` を追加する。再入力を求められた `GETPIN` では同じ画面で 2 欄を照合し、一致した場合だけ `S PIN_REPEATED` をデータ応答の前に返す。不一致で認証を試行しない。
- [x] `MESSAGE` を入力欄のない案内として扱う。`RESET`、取消、切断、ロック時に入力を破棄し、次の要求に確認欄やエラーを持ち越さない。

完了条件は、通常入力・再入力の一致と不一致・取消・情報表示の応答順を模擬会話で確認し、[模擬カウンター](../poc/p11-pinentry/summary.md)で残り 1 回とロック時の入力停止を維持すること。実際の GnuPG から届く[残り回数の案内](../phase-5-credentials/credentials.md#pin-残り回数の接続調査)は表示だけに使う。

参考 Psst の [再入力の指定](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/pinentry/src/lib.rs#L152-L179)、[一致判定](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/ui/src/lib.rs#L222-L245)、[応答順のテスト](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/pinentry/src/lib.rs#L364-L375)。

## タッチ通知の検証

- [x] [OpenPGP の購読処理](../../crates/daemon/src/bin/keyveild/openpgp.rs) が受信する `U2F_1`・`U2F_0` と `MAC_1`・`MAC_0` を [P07](../poc/p07-touch/summary.md) で評価する。U2F と FIDO2 が同じ信号になるため、対象外の WebAuthn ・パスキーを除外できるか調べる。
- [x] 識別できた経路だけを個別設定で有効にする。種類ごとに待機を管理し、同時待機・終了順の逆転・検出器の切断・ロックを試す。

完了条件は、公開する経路ごとに実機と対象アプリで待機の開始・終了、機器の抜き差しによる誤通知の有無を確認すること。未検証または識別不能な経路は無効に保つ。要求 ID のない信号を特定の認証やタッチ成功に結び付けない。

参考 yubikey-touch-detector の [通知形式](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/README.md#L105-L114)、[U2F ・ FIDO2 の待機判定](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/detector/u2f_linux.go#L224-L259)、[HMAC の機器状態管理](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/detector/hmac_linux.go#L38-L73)。

## 実装と検証

- Polkit。GLib のシグナルを一つの表示権に送り、最新の質問にだけ応答する。認証結果は completed で確定。キュー投入後の失効に備え、送信側でも表示権を再照合する。
- コードレビューで連続認証と、完了直前の案内表示に問題を確認。Rune の終了状態を引き継がないよう、スレッド開始前に分けた単一スレッドのプロセスから会話単位で子を起動する。UI の事前初期化は行わない。親子間は専用ソケットで要求と成否のみを渡す。UID 選択から質問まで同一画面を使い、最後が案内の場合は時刻付き提示と短い表示時間を最大 2 秒待つ。通信路分離と切断の試験 2 件が成功。終了時に取消と表示権を再照合し、遅れて届いた成功通知を拒否する回帰試験を追加。コードとセキュリティの再レビューで重大指摘は解消。
- Pinentry。2 欄の不一致で両方を消去し、一致時だけ確認状態を先に送る。`MESSAGE` と `CONFIRM` の取消後に次の `GETPIN` が再入力を求める [#64](https://github.com/T4ko0522/keyveil/issues/64) を修正。残り回数と応答順を含む Assuan 模擬試験 15 件が成功。
- [P10 の隔離 Sway](../poc/p10-secret-input/implementation.md#パネル描画と連続要求)で、再入力欄が物理キーを消費する [#62](https://github.com/T4ko0522/keyveil/issues/62) を修正。入力の不一致後は主入力欄へ戻す。物理キーを通す回帰試験を含む認証 UI 16 件と、同一 Pinentry への連続要求が成功。
- [P13 の起動手順](../poc/p13-performance/implementation.md#pinentry-経路)に `nixpkgs#libxkbcommon` を加え、試験名に `display::polkit::tests::isolated_final_notices_and_withdrawal` を指定する。模擬シグナルで 5 会話を別の子で実行した。案内とエラーの提示を待って仮想キーボードでそれぞれ異なる回答を送り、非表示入力と再質問の表示入力を照合した。回答取得後の模擬ロックで送信を拒否し、最終案内の待機中に取り消すと成功を返さず、次の会話も表示できた。
- Polkit 128 と専用バスで登録競合、取消、表示待ち中の Authority 消失を確認。並行ビルド中の初回は登録待ちでタイムアウトし、単独再試行で 2 件が成功した。[P16 の VM](../poc/p16-desktop-agents/implementation.md#本体の-polkit-登録と認証元の終了) で実 PAM の失敗後も同じエージェントから再認証できた。
- [P07 の評価](../poc/p07-touch/summary.md)から、今回新たに公開できる経路はない。検出器の信号は種類別に管理し、既存の `openpgp_detector` が有効な場合も通知と署名側への転送は OpenPGP のみに限定する。
