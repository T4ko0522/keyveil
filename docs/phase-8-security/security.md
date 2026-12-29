# 秘密入力と AI Sudo の検証

## 秘密入力の保護

- [x] Pinentry、AskPass、Polkit、systemd とプラグインについて、秘密を受け取るプロセスと一時的な複製を洗い出す。[秘密入力の PoC](../poc/p10-secret-input/summary.md) で描画中の複製も追う。
- [x] 入力前に `PR_SET_DUMPABLE` と `RLIMIT_CORE` を設定し、失敗時の扱いを決める。AI Sudo の [接続元照合](../../crates/cli/src/session.rs) に必要な `/proc` 参照への影響を調べ、保護するプロセスを限定する。`mlock` は対象領域とロック可能量を確認して採否を決める。

完了条件は、隔離環境で対象プロセスの設定値を確認でき、ダミー入力が送信・取消・ロック・切断後に次の要求やログへ残らないこと。消去を確認できた領域と未確認の範囲を分けて記録する。

参考 Psst の [ダンプ抑止](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/hardening/src/lib.rs#L1-L10)と [Pinentry の初期化順](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/crates/pinentry/src/main.rs#L90-L96)。

## 表示と実行の同一性

[専用 UID の表示サービス](../../crates/cli/src/display/local/broker/server.rs)は提出された `Invocation` を再検証して sudo の引数列と作業場所を描画する。[実行サービス](../../crates/cli/src/session.rs)は接続元の `cmdline` と `cwd` から要求を復元する。

- [x] 時刻付きの表示通知と同じ要求に、実行ファイルの参照先、引数列、作業ディレクトリ、認証キャッシュ設定を結び付ける。起動確定前に実行側の値と照合する。共通 IPC に引数を載せない。
- [x] 空引数・改行・引用符を含む要求で実際の引数境界と作業場所を比較する。表示後のファイル置換、リンク先変更、作業ディレクトリの差し替え、照合失敗を隔離環境で試す。

完了条件は、一致する要求だけが一度起動し、不一致時は対象を起動しないこと。同じ inode の内容変更や最終照合から実行までの変更について、検出できる範囲を明記する。

参考 sudo-proxy の [PreparedRequest](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/src/executor.rs#L971-L1019)、[差し替え試験](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/tests/pinning.rs#L78-L129)、[同一 inode での制約](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/tests/pinning.rs#L205-L220)。

## 認証と実行の形式検証

- [x] [LaunchGate](../../crates/agent/src/lib.rs) と [起動処理](../../crates/cli/src/execution.rs) に対し、表示・保留・再提示・期限切れ・取消・起動・終了の順序を変える Rust のプロパティテストを書く。キャッシュ設定は両方試す。
- [x] 同じ不変条件を Kani で有界検証する。外部の PAM や実プロセスの停止は観測イベントとして扱い、実際の通知との対応を [P05](../poc/p05-sudo-lifecycle/summary.md) で別に検証する。

完了条件は、提示前・保留中・起動前の取消や失効後に起動せず、同一要求の起動が最大 1 回であること。認証拒否と起動後の失敗を混同せず、停止未確認時は結果不明になること。探索した入力と遷移数の上限を結果に添える。

参考 sudo-proxy の [検証条件と入力生成の分離](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/src/prop.rs#L1-L14)と [Kani の検証範囲](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/src/proofs.rs#L1-L21)。[TLA+ の承認・重複実行モデル](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/proofs/tla/README.md#L39-L58)は検証項目の選定に使い、Keyveil の検証コードは Rust に統一する。

## 検証記録

一時 Rust 試験の後、対象を絞って Cargo で再検証した。

### 入力プロセス

Pinentry、SSH ・ Git ・ sudo AskPass、Polkit、systemd（中継を含む）、age ・ PKCS#11 の UI ヘルパーは起動時に dumpable と core の両上限をゼロにする。失敗時は入力前に終了する。AI Sudo では専用表示サービスと AskPass に適用し、CLI と実行サービスには適用しない。隔離した Rust 子プロセスで設定値、再設定、親の exe 参照を確認した（未定義で失敗後に成功）。参考は [Psst の MPL-2.0](https://github.com/phisch/psst/blob/851c599c599e1dbaba48c6336ff41971f210826e/LICENSE)。実装は独自。

- Rune の所有領域と描画要素の消去範囲は [P10](../poc/p10-secret-input/summary.md) のとおり。全フレーム・ IME ・外部ライブラリは未確認。ロック上限は 8 MiB、再配置される複製を網羅できないため mlock は採用しない。
- Pinentry ・ AskPass は応答を直接 FD に出し、標準出力の行バッファに残さない。Polkit の C 応答用複製は送信直後、systemd 中継と PKCS#11 FFI は Zeroizing の破棄時に消去する。
- age と PKCS#11 ・ PIV の UI ヘルパーで [flush 中まで PIN を保持する問題](https://github.com/T4ko0522/keyveil/issues/63)を修正。[応答試験](../../crates/credentials/tests/support/pin_response.rs)では全バイト境界の書き込み失敗、flush 失敗、取消・入力拒否を検証した。元領域の初期化済み 128 バイトは書き込み成功時は flush 前、それ以外は関数から戻るまでに全てゼロで解放された。次の要求では新しい値だけを返した。送信先と OS 内部は観測外。
- age の上流 SecretString と PKCS#11 ・ PIV の C バッファを持つ親には保護が及ばない。親を先に保護すると子から親の exe が照合できないため対象外。

追加の隔離試験では、保護前に読めた子の /proc の exe が保護後は同じ UID の親から参照できず、子から親への照合は維持できた。再入力、応答失敗、回答保持後の失効は [P10 の記録](../poc/p10-secret-input/implementation.md#再入力と回答を保持した後の失効) を参照。

- Polkit の cookie を従来の CString で渡すと、解放直前にダミー値が一部残った。応答と cookie の C 変換を共通化し、呼び出し成功・失敗ともに領域の消去を確認。レビューで指摘された JSON 復号中の複製は、親子間の専用ソケットで cookie を長さ付きのバイト列に分けて回避した。共通 IPC は変更していない。受信領域を直接参照し、不正な長さや文字を拒否する。符号化した領域の消去、境界値、取消・拒否など 6 件が成功。セキュリティ再レビューで指摘の解消を確認。[Polkit 自身が保持する複製](https://github.com/polkit-org/polkit/blob/master/src/polkitagent/polkitagentsession.c#L184-L186) と D-Bus 内部は観測外。
- systemd 中継は、応答・取消・送信失敗・途中切断・不正な文字列や識別子で受信領域が解放前にゼロになることを確認。Polkit の受信領域も正常受信と途中切断で消去を確認した。両経路の専用ソケット試験では、切断後の次要求に古い値が混ざらず、標準出力・標準エラーにもダミー値が残らなかった。

Cargo で credentials の表示・メモリ 40 件、Pinentry 14 件、応答領域 1 件が成功した。追加の試験を含む再検証では Polkit 12 件、systemd 14 件が成功した。ホストの実ユーザーへの問い合わせは除外した。

[P10 の隔離 VM](../poc/p10-secret-input/implementation.md#microvmnix-での連続要求)で、実際に入力を受けるプロセスの保護設定と、送信・取消・ロック・切断後の応答とログを確認した。次の要求に前の入力は混ざらず、診断出力と journal にも残らなかった。

### 起動照合

ローカルの AI Sudo と認証ブローカーは、[NixOS モジュール](../../prompts/distribution/nixos.md#認可サービスの設定)または [AppImage の導入設定](../../prompts/distribution/appimage.md#認可サービスの設定)で管理者が明示的に有効にする。管理者が指定した固定 UID の表示先と、有効かつ未ロックのローカル Wayland セッションを要求ごとに[照合する](../../crates/daemon/src/logind/display.rs)。システムサービスでは接続相手の PID が `MainPID` と一致し、logind がその PID の所属セッションを返す必要がある。

ユーザー起動時は、[配布時に設定したブローカーごとのソケット](../phase-7-compatibility/compatibility.md#ユーザー起動の表示先を配布する場合)から[接続役](../../crates/daemon/src/bin/keyveil-display-connect.rs)を要求時だけ起動する。接続役はログインユーザーの権限で動き、追加の Linux capability を持たない。ユーザーのランタイムディレクトリにある番号付き Wayland ソケットのうち、所有者・接続相手の UID と管理者が指定した実行ファイルが一致するものを選ぶ。照合不能な候補がある場合や、該当する候補が一つに決まらない場合は接続済み FD を渡さない。

専用 UID のブローカーは探索前に [logind](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html) の通知を購読する。受け取った接続の UID を確認し、`SO_PEERPIDFD` で得た元の接続相手の pidfd を [systemd の GetUnitByPIDFD](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html) に渡す。[所属先の照合](../../crates/daemon/src/logind/display/user.rs)では `seat0` の前景とユーザーの表示先が一致することを求める。`session` は前景の scope に限定する。`user-manager` は[ログイン間で共有される](https://www.freedesktop.org/software/systemd/man/latest/pam_systemd.html)ユーザーマネージャー配下を許し、照合時に座席付きのログインがその 1 件だけであることを求める。指定した条件を満たせなくても他の方式に切り替えない。

ログインの特定後は logind のマネージャーと対象セッションの[通知を購読する](../../crates/daemon/src/logind/display/signals.rs)。ユーザー起動では座席とユーザー、システムサービス起動では対象 unit の通知も購読する。`user-manager` ではログインの増減時に一覧を再確認する。

ロック通知、前景の切り替え、ログアウト、接続断などで処理中の要求を失効させる。定期照合に加え、起動許可や応答の引き渡し前にも再照合する。Git ・ SSH ・ OpenPGP の入力画面を開く際は、操作開始時の接続と同じ生存中のプロセスであることを確認する。

実行ファイルの照合はログインユーザー権限の接続役に依存する。ユーザーが制御できる起動環境やライブラリ、実際の画面制御権は検証しない。同じ UID ・実行ファイル・所属先の別インスタンスが唯一の候補なら区別できず、同じプロセスの制御権返却・再取得も検知できない。[P22 の検証結果](../poc/p22-user-wayland/summary.md)

CLI とビルド時に指定した nh プラグインは、実行ファイルと作業場所の参照を保持する。表示サービスは[提出内容](../../crates/cli/src/display/local/broker/submission.rs)から要求 ID、期限、キャッシュ設定、Invocation、両参照の識別情報を束ねたダイジェストを計算する。依頼元のテーマや出力先は採用しない。実行元の情報は申告として扱い、[認証方式の指定](../phase-4-agent-sudo/agent-sudo.md#認証方式の表示と入力)は案内とパスワード入力の可否にだけ使う。nh の元コマンドや差分は補足表示とし、実行する sudo の引数列を常に主表示に使う。

時刻付きの提示通知を受けた後、キャッシュ有効時は表示サービスが 3 秒を計る。保留中は進めず、再提示後に残り時間を計る。実行サービスは[専用 UID からの直接接続](../../crates/cli/src/session/approval.rs)で、ダイジェスト、要求 ID、期限、キャッシュ設定、表示世代、提出元と実行先の PID、セッション ID を照合する。[デーモンの承認](../../crates/daemon/src/launch.rs)と許可ファイルも一度だけ消費し、起動直前に再照合する。ロック通知、期限切れ、接続断で失効し、実行中なら停止を要求する。管理対象の compositor は信頼する。提示通知は利用者が読んだことや明示的に同意したことを保証しない。

ローカルと SSH は [共通の検証](../../crates/core/src/executable.rs)で、対象とシンボリックリンクを含む経路が root 管理下にあり、一般ユーザーが書き換えられないことを要求する。作業場所は保持したディレクトリ FD で指定する。sudo は実行ファイルをパスで開くため、管理者による変更やマウントの変更まで防ぐ保証はない。

準備から終了まで許可ファイルの同じ inode を保持する。実行サービスの照合・許可・出力 FD と疑似端末の分離試験 20 件に成功。キャッシュの有無それぞれで準備後の引数変更、参照先変更、失効、期限切れ、切断、重複確定など 12 通りを拒否した。文書レビューを受け、[起動境界試験](../../crates/cli/src/session/boundary.rs) に同じ内容の別ファイルへの置換と同一 inode への追記を加え、両方とも起動前に拒否されることを確認した。成功時は sudo に渡す引数からダミーの Rust 子を起動し、空引数、改行、引用符と作業場所を確認した。専用の試験では時計と cmdline を差し替えた。セキュリティ再レビューで新たな指摘なし。

追加の一時 Rust 試験は実際の別プロセスの /proc を使用。sudo と mcp-sudo、両キャッシュ設定で正常、作業場所の変更・差し替え、リンク先変更、接続断の計 20 通りを確認した。実際の sudo は起動していない。

最終照合の試験を含む CLI の 42 件が成功した。再実行は `cargo test -j1 -p keyveil-cli --lib -- execution:: session:: streams:: terminal:: mcp::`。起動境界では sudo と mcp-sudo について両キャッシュ設定で表示文字列と実引数を比較し、同じ 12 通りの変更・取消を拒否した。[非特権のプロセス試験](../../poc/agent/tests/process.rs)も起動前後の取消と結果判定など 11 件が成功。

[P05 の VM](../poc/p05-sudo-lifecycle/implementation.md#認証応答待ちの取消の再検証)では実 sudo と systemd を使い、起動前後と PAM 応答待ちの取消で停止を確認した。停止を確認できない場合は結果不明を維持する。

[最終照合中の失効試験](../../crates/cli/src/session/boundary.rs)では、許可を消費してから起動対象を再照合する間に、許可削除・置換、期限切れ、片方向・双方向の切断、二重確定、取消を挿入した。CLI と MCP、キャッシュの有無を組み合わせた 28 通りで起動を拒否した。元の許可ファイルが残る 20 通りでは、再利用も拒否した。最終照合と OS のプロセス生成は一体の操作ではない。照合後の切断では停止を要求し、停止を確認できなければ結果不明とする。

### 状態遷移

キャッシュの有無それぞれで固定シード 4,096 列 × 16 遷移と境界 8 列を確認。さらに認証成功・拒否を分けた 13 種類の入力で 4 遷移の全 57,122 列を確認した。保留・再提示・取消の単体試験 3 件も成功。レビューを受け、認証拒否と終了コード 0 が矛盾する場合は結果不明とし、CLI も非ゼロにした。

待機時間、期限、許可の消費を 250 通りで照合した。時刻が u64 の上限まで 3,000 ms 未満だと加算の飽和で待機時間が短縮された。期限を表現できない提示を拒否する修正後に成功した。実機時刻での発生は確認していない。

通常の再検証は `cargo test -j1 -p keyveil-agent --lib hold_tests::` と `cargo test -j1 -p keyveil-cli --lib execution::`。

Kani 0.69.0（CBMC 6.11.0）で両方成功。[検証用クレート](../../poc/agent/kani/Cargo.toml)は、[LaunchGate](../../crates/agent/src/gate.rs)、[Outcome](../../crates/core/src/outcome.rs)、[Reason](../../crates/history/src/reason.rs)、[判定処理](../../crates/cli/src/execution/lifecycle.rs)を直接読む。CLI と同じ[検証コード](../../crates/cli/src/execution/properties.rs)を使い、GUI やプロセス生成は依存に含めない。状態遷移と型は本体からモジュールへ移したもので、検証用の複製はない。

- `countdown_and_commit` は提示、経過、現在、期限の各 u64 と許可の成否を探索。287 項目中失敗 0。
- `bounded_presentation_and_execution` は両キャッシュ設定で任意の 8 バイトを 13 種の入力に対応させ、8 遷移を探索。529 項目中失敗 0、到達不能 1。未対応の呼び出しに関する警告が出たが、探索内での到達は報告されなかった。

OS、PAM、表示権、実プロセス停止はモデル外。[手動 CI](../../.github/workflows/kani.yml) は一度の起動で次の 2 件を独立に検証する。`f880427` で [countdown_and_commit](https://github.com/T4ko0522/keyveil/actions/runs/51947513435/job/160611707892) と [bounded_presentation_and_execution](https://github.com/T4ko0522/keyveil/actions/runs/51947513435/job/160611708110) の各ジョブが対象 1 件、失敗 0 件で完了した。参考は [sudo-proxy の MIT ライセンス](https://github.com/tarides/sudo-proxy/blob/be656fad653189a7223cded14a323305c6eb96af/LICENSE)。

ローカルでは Kani 0.69.0 の導入済み環境で実行する。プロジェクトの開発シェルには Kani を含めない。

```sh
cargo kani --manifest-path poc/agent/kani/Cargo.toml --harness countdown_and_commit
cargo kani --manifest-path poc/agent/kani/Cargo.toml --harness bounded_presentation_and_execution
```

同じクレートの `cargo test --locked --manifest-path poc/agent/kani/Cargo.toml --lib` でも、固定シードの列、57,122 列の全探索、時刻境界の 3 件が成功した。対象の Clippy も警告なし。本体では CLI の起動・結果判定 17 件、agent の保留 3 件、core の 36 件、history の 4 件が成功した。別途 Niri 実機で出力・ Wayland 機能・キーボード配列の取得 3 件も成功した。
