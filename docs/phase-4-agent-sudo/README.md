# Phase 4　AI Sudo と実行履歴

[Codex のスレッド別モデル表示 #127](https://github.com/T4ko0522/keyveil/issues/127) を実装。[モデルの情報源](identity.md#codex)は履歴に残し、承認画面ではモデル名に注記を付けない。日英の表示試験各 14 件が通過。[隔離試験](../poc/p08-agent-identity/summary.md)で履歴と並行スレッドの分離を確認。実画面でのモデル切り替えは未確認。

[表示権の取得・監視・返却](../../crates/daemon/src/lease.rs)を共通化し、ローカルと SSH の起動判断を [Request Coordinator](../../crates/cli/src/request.rs) に移した。契約試験で旧世代からの起動拒否、承認の一回性、UI 終了後の返却と停止未確認時の切断を確認。隔離 Sway と専用 daemon では保留中の撤回、Pinentry の再入力とロック、Polkit の完了と撤回を確認した。[SSH 先での実行試験](../phase-12-remote/remote.md#ssh-本体の検証)はこの移行前に実施。ローカルでは移行後も[専用 UID での表示と実 sudo の起動](../poc/p05-sudo-lifecycle/implementation.md#専用-uid-の表示と起動許可)を確認した。

隔離 VM の実 UI と実 sudo で、[文字選択中の起動保留と解除後の実行](../poc/p04-presentation/implementation.md#実-sudo-と文字選択)を確認した。

[#78](https://github.com/T4ko0522/keyveil/issues/78) の回帰試験 2 件を追加。起動後 5.2 秒の状態を模擬し、UI の応答を保留したまま実ソケット経由で終了コード 0 と 7 を取得できた。応答後に成功・失敗の画面状態が一致し、取消時は画面が閉じ切る前に許可を撤去して切断した。実機で中断した発端と、修正版による構成切り替えは未確認。

[P06 の隔離 VM](../poc/p06-sudo-cache/implementation.md#端末別の認証と失効)で sudo の端末別キャッシュを検証した。各端末の初回と期限後に再認証し、同じ端末の期限内の要求では再利用した。

[#83](https://github.com/T4ko0522/keyveil/issues/83) の[隔離 VM 試験](../poc/p05-sudo-lifecycle/implementation.md#起動前の再確認の遅延)で 10 条件が通過した。起動前の確認が遅れても実 sudo の結果と履歴が一致し、保留中は起動せず、再展開後に実行できた。

[起動前の遅延 #83](https://github.com/T4ko0522/keyveil/issues/83) と[切断後の結果 #89](https://github.com/T4ko0522/keyveil/issues/89) を再レビュー。起動許可の失効、終了通知の欠落・部分受信、停止確認の試験を再実行した。隔離 journal の認証拒否試験は初回に失敗し、単独での再実行は 3 回とも成功した。

[終了履歴の保存失敗 #93](https://github.com/T4ko0522/keyveil/issues/93) を修正。模擬デーモンの拒否後に履歴保存を失敗させ、CLI の終了コードと MCP の拒否結果が保持されることを確認。受付失敗時は表示要求を送らない。

[昇格セッション切断時の結果誤判定 #89](https://github.com/T4ko0522/keyveil/issues/89) を修正。停止の確認と結果の確定を分け、起動応答の喪失、終了通知の欠落・部分受信、完全受信を検証。実行制御、sudo、MCP の対象 42 件が成功。

[起動確定待ちの期限 #83](https://github.com/T4ko0522/keyveil/issues/83#issuecomment-8089750586) を修正。応答待ちの失効・期限切れを含む対象 68 件が通過。

[起動後の取消 #82](https://github.com/T4ko0522/keyveil/issues/82) を修正。[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#起動済みのプラグインの取消)でセッションの終了が遅れても対象が完了前に停止することを確認した。

[昇格後の中断と終了コードの取りこぼし #78](https://github.com/T4ko0522/keyveil/issues/78)、[短い処理の結果表示の欠落 #56](https://github.com/T4ko0522/keyveil/issues/56#issuecomment-8087085321) を修正。[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#昇格セッションと監視の遅延)で遅延時の完了と画面ロック時の停止を確認した。

[実機での再試行](https://github.com/T4ko0522/keyveil/issues/78#issuecomment-8089496033)では `nh os switch` と履歴の終了コードがともに 0 で、稼働中と次回起動用の構成は第 409 世代で一致した。第 408 世代と同じ `1aadbf4` の本体とプラグインが使われたため、修正版での実機検証は両方の更新後に行う。

[PAM 応答待ちの取消 #75](https://github.com/T4ko0522/keyveil/issues/75) を修正。[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#認証応答待ちの取消の再検証)で認証の解放前の停止と後続要求への復帰を確認した。起動準備で cgroup のハンドルを固定し、切断による通常の停止から 2 秒後も残るプロセスを強制終了する。停止の確認期限は 4 秒で、未確認時は結果不明を維持する。固定ハンドルと確認失敗を含む関連 35 件と CLI の Clippy が成功した。

[起動準備中の保留 #69](https://github.com/T4ko0522/keyveil/issues/69) を切断と区別。キャッシュの有無にかかわらず、未消費の許可で再提示でき、取消・失効時は起動しないことをソケット試験で確認した。

[短いコマンドの結果不明 #56](https://github.com/T4ko0522/keyveil/issues/56) を修正。終了コードによる判定、認証拒否の区別、描画の遅延・通知欠落時の実行中表示をテストした。隔離 VM でも待機時間のない処理の結果と終了コードを CLI ・ MCP、キャッシュの有無で確認した。変更後の実機表示は未確認。

[自己更新時の中断 #55](https://github.com/T4ko0522/keyveil/issues/55) の修正版 `1aadbf4` を desktop に適用。`nh os switch` は終了コード 0 で成功し、稼働中と次回起動用の構成が第 408 世代で一致した。Keyveil の履歴は成功で、再起動後の keyveild は待機状態に戻った。完了アニメーションは目視未確認。

ドライランと一時サービスの検証に加え、[再起動待機の結合試験](../../poc/daemon/tests/upgrade.rs) 1 件と単体試験 5 件が通過。隔離した D-Bus で実際の keyveild と systemctl を使い、表示権の返却後に再起動を要求し、完了待ちの間は新しい表示要求を拒否することを確認した。

nh の差分に増加・減少それぞれの NAR サイズと、起動から差分取得までの時間を追加。[バージョン更新の模擬画面](../phase-2-overlay/overlay.md#コマンドの表示)と狭い幅での折り返しを確認。サイズ取得を並列化し、実機で既存世代の読み取り検証 2 件が通過した。構成の適用は行っていない。

nh の差分では `ε` と `∅` を省き、追加を緑の `+`、削除を赤の `-` で表示する。模擬画面と対象テスト 7 件で、設定ファイルの追加・削除とバージョン・サイズ差分を確認した。

承認画面で作業場所、Git ブランチ、パッケージ差分を色分けし、本文とコードの間隔を 8 px にした。nh の起動引数を照合して通常時に表示し、展開時は昇格用コマンドを表示する。[模擬画面 3 種](../phase-2-overlay/overlay.md#コマンドの表示)と対象テスト 37 件で、引数の順序、長いパスの全文コピー、履歴への非記録を確認。実機への適用は行っていない。

[nh プラグイン](../../plugin/nh/README.md) を任意導入できるようにした。実機での既存世代間の比較を含む対象テスト 41 件と Home Manager の有効・無効を確認。模擬の nh で表示要求が拒否されるところまで検証した。実際の昇格と構成の適用は未検証。

Keyveil の Rune UI から実 sudo を起動し、受付と終了を履歴に記録する。

- [作業項目と完了条件](agent-sudo.md)
- [関連する製品仕様](../../spec.md)

[実行元の判別設計](identity.md) で [Codex Desktop の判別不具合](https://github.com/T4ko0522/keyveil/issues/7) を修正。対象テスト 40 件が通過し、実セッションで OpenAI と設定モデルの推定を確認。Wayland 実画面でも OpenAI アイコンと推定モデルが履歴に一致。推定ラベルを外し、失敗後もモデル名が残ることを実画面で確認した。

app-server の `-c` とユーザー設定を併用する回帰テストを追加。Codex の 6 件が通過した。

[Pi の設定不備](https://github.com/T4ko0522/keyveil/issues/9)と [Claude Code の開始通知](https://github.com/T4ko0522/keyveil/issues/10)でモデルが消える問題を修正。agent ・ CLI の 80 件、ロゴの 3 件、対象の Clippy が通過。

一時 HOME と Rust 製のローカル模擬 API を使い、Claude Code 2.1.353、OpenCode 2.6.4、Pi 1.10.0 の実 CLI からシェルツールを通して受付・終了履歴を確認。全てモデルは `claude-sonnet-4-6`、接続先はローカルのため不明。Pi の実行元は推定。[OpenCode のプラグイン単独の寄与](../poc/p08-agent-identity/implementation.md#opencode-のプラグイン)も確認。外部サービスへの送信は未検証。

実機で [Rune 終了時の履歴欠落](https://github.com/T4ko0522/keyveil/issues/11)を修正し、成功・取消・結果不明を確認。[切断後の許可ファイル](https://github.com/T4ko0522/keyveil/issues/12)を CLI 側でも削除するよう修正。実測は [P05](../poc/p05-sudo-lifecycle/implementation.md)・[P06](../poc/p06-sudo-cache/implementation.md) に記録。

[長い接続先名の表示崩れ](https://github.com/T4ko0522/keyveil/issues/13)も修正。CLI ・ daemon ・ overlay の対象テスト 84 件と Clippy が通過。

認証後のコマンド失敗と終了コードの返却を確認。連続実行での[再認証](https://github.com/T4ko0522/keyveil/issues/15)と[タッチ案内の標準出力への混入](https://github.com/T4ko0522/keyveil/issues/14)を記録した。

[#14](https://github.com/T4ko0522/keyveil/issues/14) と [#15](https://github.com/T4ko0522/keyveil/issues/15) の原因調査に着手。sudo の認証範囲とコマンド出力の境界を確認する。

専用端末と起動直前の取消確認を実装。CLI の 22 件と Clippy が通過。

2026-12-20 実機検証を再開し、[認証案内の分離](../poc/p05-sudo-lifecycle/implementation.md#専用端末での認証案内)と[同じ端末での認証再利用](../poc/p06-sudo-cache/implementation.md#専用端末の再利用)を確認。両要求とも成功した。

実 sudo 成功時の[標準エラー 161 バイトを再調査](../poc/p05-sudo-lifecycle/implementation.md#標準エラーの再調査)。4 回とも再現せず、出力処理は変更していない。

コマンド展開、文字選択、折りたたみ、非表示で起動許可を失効させる。再提示まで待機し、キャッシュ有効時は残り時間から再開する。保留中の取消・失効、起動後の継続を Rust で検証した。

`keyveil history --stats` は絞り込み後の要求を ID でまとめ、種別・結果別に件数と合計・平均時間を表示する。受付だけの要求は `received` とし、平均は JSON で null。ライブラリ 3 件と CLI 2 件で重複、結果不明、空履歴を確認した。

実行前プレビューの情報源と要求の照合を実装。Agent の申告と Native の観測を分け、Provider は要求・実行ファイル・引数・作業場所を照合する契約を追加した。比較用プロセスの実試験で別セッション・別ディレクトリとの分離と親終了後のソケット削除を確認。通常ファイルの数値指定 chmod に限定し、ディレクトリやシンボリックリンクを除外する。対象 8 件、Pi 8 件と Clippy が通過。

実コマンドと変更計画を別に表示する。AI の申告が観測と異なる場合、警告対象の引数だけの着色、展開中の保留を対象テストで確認した。[Nix ラッパー経由の Claude Code](../poc/p08-agent-identity/implementation.md#nix-ラッパー経由の-claude-code)でハーネスを検出した。

所有者・グループ変更と削除の表示を追加。[coreutils の誤認 #26](https://github.com/T4ko0522/keyveil/issues/26) を再現し、実行名と実体を照合するよう修正。agent 11 件と CLI 4 件、Clippy が成功した。

systemctl の変更予定と取得した現在の状態を区別した。実 system bus でロード済みの dbus.service を読み取り、サービスや認証状態は変更していない。

[別の仮想端末からの再利用拒否と 5 分の境界](../poc/p06-sudo-cache/implementation.md#呼び出し元の分離)を確認。session の 6 件と Clippy が通過した。

[文字選択中の起動保留 #30](https://github.com/T4ko0522/keyveil/issues/30) を修正。Rune のヘッドレステストで、変更計画を閉じた後や折りたたみから戻った後も選択が残る間は起動できず、選択解除後は新しい許可だけが有効になることを確認した。

[認証拒否 #36](https://github.com/T4ko0522/keyveil/issues/36) を修正。実行状態の対象 9 件と隔離 journal 試験 1 件が通過し、別 PID ・別 unit ・期間外の拒否を除外して認証拒否とコマンド失敗を区別した。実機の拒否は未検証。

Niri 実機で専用の空の実行時ディレクトリを指定し、daemon に接続できない状態で true を要求した。CLI は終了コード 1、履歴は failed 1 件（96 ms）。[パスワード未入力と重複要求](../poc/p05-sudo-lifecycle/implementation.md#パスワード未入力と重複要求)も確認した。

desktop の sudo 用 U2F 設定を復元してビルドした。第 400 世代との PAM の内容差分は sudo のみ。適用時の認証がタイムアウトしたため、適用後のタッチ認証と終了判定の再検証は保留。

[OpenCode の単独起動 #43](https://github.com/T4ko0522/keyveil/issues/43) を修正し、[実 CLI と模擬 API で DeepSeek の識別](../poc/p08-agent-identity/implementation.md#opencode-と-deepseek-の識別)を確認した。

[CI の切断試験](https://github.com/T4ko0522/keyveil/actions/runs/51325621913)でクライアント破棄直後の終了判定が失敗した。端点の複製を残すと[同じ失敗 #45](https://github.com/T4ko0522/keyveil/issues/45)を再現した。CI で複製が残った原因は未確定。本体と同様に明示的に接続を終了する試験に変更し、対象 5 件が成功した。

AI Sudo と nh のパスワード認証を実装。[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#yubikey-なしのパスワード認証)で誤入力後の再試行、入力の取消、構成の切り替えを確認した。実機への適用は未実施。

[認証方式の表示と入力](agent-sudo.md#認証方式の表示と入力)を 4 通りから選べるようにした。プレビューで YubiKey 専用時の案内行の非表示と、パスワードのみ・両方の入力欄の鍵アイコンを確認した。[パスワード認証の隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#yubikey-なしのパスワード認証) で全方式と設定省略時の動作を検証した。
