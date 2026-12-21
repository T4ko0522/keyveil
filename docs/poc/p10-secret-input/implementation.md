# P10　Rune 秘密入力の検証

1. ダミー値で SecretInput、take_secret、コピー、切り取り、Undo、貼り付け、IME、Debug と描画時の複製を確認する。
2. 送信、折りたたみ、切断、ロック、次の要求を模擬する。

## 環境と実測

2026-12-19、固定した Rune の SecretInput で貼り付け時の改行除去、マスク、Debug、コピー・切り取り・ Undo ・ IME の拒否を確認した。take_secret 後と折りたたみ・取消・切断・ロックを模した破棄後に再送できなかった。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-credentials --lib` で再現できる。 [合格条件](summary.md)

## 仮想キーボードと表示権の失効

2026-12-20、[隔離 Sway](../p03-input-region/implementation.md#仮想-2-出力での切替)で、開発版 SSH AskPass に模擬の表示権を付与した。開発シェル内で次のコマンドを使う。

```sh
cargo build --offline -p keyveil-credentials --bin keyveil-ssh-askpass
cargo build --offline --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim nixpkgs#libxkbcommon -c poc/target/debug/wayland target/debug/keyveil-ssh-askpass --askpass
```

2 回ともダミー 5 文字を入力し、Caps Lock 警告の点灯・消灯と米国配列からドイツ配列への切替を確認。Sway の配列名と入力欄下の画素の変化を照合した。模擬の Revoked 後は Release が返り、標準出力は空でプロセスが失敗終了した。実 SSH 接続とホストのロックは行っていない。

初回の検証では模擬 daemon から表示中の AskPass に Focus を返した。Sway 1.12 では on-demand の再要求から 850 ms 間にキーボードの enter が届かず、入力欄をクリックした後に届いた。ダミー入力、配列切替、失効後の返却も確認した。ホストの入力先は変更していない。

## 実 CLI からのフォーカス要求と失効

開発シェルで `cargo build --offline -p keyveil-cli --bin keyveil -p keyveil-daemon --bin keyveild` を実行し、上記の AskPass と同じディレクトリに置く。検証コマンドの `--askpass` の後に `--focus`、`--sleep`、`--crash` のいずれかを追加する。各モードは専用 D-Bus の模擬 logind と開発版 keyveild を使う。

Sway 1.12 で通常表示中に背面端末がキーを受け取ることを確認。実 CLI の `keyveil focus` で排他的入力を要求すると、クリック前に `wl_keyboard.enter` が届いた。

- `--focus` は折りたたみで背面端末へのキー配送が戻り、再度の明示操作で入力できた。ロック状態の照会が常に解除済みでも、Lock 通知で daemon が Locked を経て Idle に戻った。
- `--sleep` は PrepareForSleep の開始で Locked になり、AskPass の終了後も復帰通知までロック状態を維持した。

両モードでクリックせずにダミー文字を入力し、配列を切り替えた。失効後は背面端末へキーが届き、AskPass の終了コードは 1、標準出力は空。表示要求のない開始前・終了後とスリープ中は `keyveil focus` が終了コード 1 で拒否された。ホストのセッションは変更していない。

`--crash` は排他的入力中に専用 AskPass を強制終了し、表示権の返却と背面端末へのキー配送を確認した。

[再レビュー](https://github.com/T4ko0522/keyveil/issues/38) で古い loginctl の呼び出しと旧レイアウトの座標を修正。経過時間だけが変わる通知を状態遷移として数えないようにした。既定テーマと 1280 × 720 の隔離 Sway で、クリック入力、`--focus` 4 回、`--sleep`、`--crash`、次節のクリップボード 5 ケースが通過した。

[描画応答待ちの変更 #23](https://github.com/T4ko0522/keyveil/issues/23) について、空の HOME とデバッグ情報なしの dev ビルドで比較すると、f92e19f 単体では入力前に AskPass が終了した。`crates/credentials/src/display.rs` だけを作業ツリーの内容に替えると、模擬ロックとスリープの両方で入力と失効を確認できた。

## 専用クリップボードと要求間の分離

前節と同じ作業ツリーで、開発シェル内から `nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim nixpkgs#libxkbcommon nixpkgs#wl-clipboard -c poc/target/debug/wayland target/debug/keyveil-ssh-askpass --askpass --clipboard` を実行した。専用の Sway と模擬 logind を使い、同じ daemon に AskPass を 5 回接続した。

- Ctrl+A で選択した後の Ctrl+C と Ctrl+X で通常・プライマリの両方のクリップボードは元の値を維持し、送信時に入力した 5 文字が残った。別の要求で Ctrl+A 後に 1 文字入力し、全体が置き換わることも確認した。
- 折りたたみ後のホバーで配列名が再表示され、再展開して送信した値は新しい 1 文字だけだった。
- 模擬ロックで失効した要求は標準出力が空で、次の要求は新しい 1 文字だけを返した。

## メモリ消去の検証

`nix develop -c cargo test --offline --locked -p keyveil-overlay --features rune-ui --test secret_memory` が成功した。テスト専用アロケーターは、所有中の領域を標準アロケーターへ返す直前に読み取る。通常の String は消去されない負の対照として検出できた。

Rune の SecretInput の破棄、Close ・ Escape ・折りたたみ後の状態破棄、別の値への置換では、元の領域の 128 バイト全てがゼロだった。全領域を初期化後に長さを 64 バイトへ縮めてから渡し、長さの外側も観測した。送信時には同じ領域が応答へ移り、状態破棄後も解放されず、応答破棄時に消去された。

この検証は返却時点の元の領域に限定する。イベント直後の消去時刻、スタック、レジスター、アロケーター外の複製は測定していない。実 IME も未検証。

同じテストで Rune 7e4a514 の secret_input が作成する InputSpec 内の TextEdit も観測した。元入力と同じ値を持つ別領域で secure が有効であり、要素の破棄時に初期化済みの 136 バイト全てがゼロだった。元入力は要素を捨てても残った。内部公開フィールドから初期化済みの文字列長だけを取得し、余剰容量は読んでいない。

固定版の secret_input → text_input → TextEdit::view_snapshot_inner は文字列を複製し、secure な入力は InputSpec のプールを使わない。TextEdit::drop は wipe を呼ぶ。上の実測はこの要素の破棄に限定し、フレーム内の全複製や実際の表示フレームでの消去時刻は保証しない。
