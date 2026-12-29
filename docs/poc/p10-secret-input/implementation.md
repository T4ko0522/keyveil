# P10　Rune 秘密入力の検証

1. ダミー値で SecretInput、take_secret、コピー、切り取り、Undo、貼り付け、IME、Debug と描画時の複製を確認する。
2. 送信、折りたたみ、切断、ロック、次の要求を模擬する。

## 環境と実測

2026-12-19、固定した Rune の SecretInput で貼り付け時の改行除去、マスク、Debug、コピー・切り取り・ Undo ・ IME の拒否を確認した。take_secret 後と折りたたみ・取消・切断・ロックを模した破棄後に再送できなかった。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-credentials --lib` で再現できる。 [合格条件](summary.md)

## 仮想キーボードと表示権の失効

以下の Pinentry ・ AskPass を直接起動する手順は認可移行前の記録。現行版は [OpenPGP](../p19-managed-agent/implementation.md#本体との統合)、[SSH](../../phase-5-credentials/credentials.md#ssh-の応答先)、[Git HTTPS](../../phase-6-desktop/desktop.md#git-https-の認証先)、[sudo](../../phase-6-desktop/desktop.md#sudo-の応答先) の各認可サービスを通す。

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

上記の検証は返却時点の元の領域に限定する。イベント直後の消去時刻、スタック、レジスター、アロケーター外の複製は測定していない。実 IME も未検証。

同じテストで Rune 7e4a514 の secret_input が作成する InputSpec 内の TextEdit も観測した。元入力と同じ値を持つ別領域で secure が有効であり、要素の破棄時に初期化済みの 136 バイト全てがゼロだった。元入力は要素を捨てても残った。内部公開フィールドから初期化済みの文字列長だけを取得し、余剰容量は読んでいない。

固定版の secret_input → text_input → TextEdit::view_snapshot_inner は文字列を複製し、secure な入力は InputSpec のプールを使わない。TextEdit::drop は wipe を呼ぶ。上の実測はこの要素の破棄に限定し、フレーム内の全複製や実際の表示フレームでの消去時刻は保証しない。

## 再入力と回答を保持した後の失効

固定版 Rune 6e57ad7 の編集ライブラリとダミー値を使った。リンク負荷を抑えるため Rust の一時テストから状態処理を実行し、描画要素を生成する部分は除外した。

- 再入力の一致・同じ長さの不一致、Close、Escape、非表示、折りたたみで主入力と再入力を別々に観測した。一致時は主入力だけが応答に移った。それ以外の領域は操作直後に解放され、初期化済みの 128 バイトがすべてゼロだった。
- AskPass と Pinentry で正常送信、途中の書き込み失敗、flush 失敗を確認。AskPass は変更前に flush 中も値を保持していた。修正後は両方とも flush 前に元領域を消去し、書き込み失敗時も消去した。失敗時に送信完了通知はなかった。
- 模擬デーモンとパイプで、回答保持後の応答先切断（通知引き継ぎ中・完了確認中）、表示権失効、デーモン消失を確認。いずれも回答は返らず、弱参照は失効し、観測した表示権の通信にダミー値はなかった。この試験で確認したのは所有権の解放まで。

描画を含む再検証は次を順に実行する。

```sh
cargo test -j1 -p keyveil-credentials --test secret_memory
cargo test -j1 -p keyveil-credentials --lib display::lease::
cargo test -j1 -p keyveil-overlay --features rune-ui --test secret_memory
```

## パネル描画と連続要求

Rune 6e57ad7 で [パネルの view を通す試験](../../../crates/overlay/tests/secret_memory.rs)を実行した。主入力と再入力を別々に追跡すると、各 TextEdit の複製は最初の `Runtime::frame` が戻った時点ではまだ解放されていなかった。Close、Escape、折りたたみ、非表示の各操作後、次のフレームが戻るまでに解放され、返却直前に観測した文字列部分は全てゼロだった。ほかの複製と外部ライブラリの保持領域は観測していない。

開発シェルで以下を実行する。専用の Sway、D-Bus、模擬 logind と開発版 keyveild を使う。

```sh
cargo build -j1 -p keyveil-credentials --bin keyveil-pinentry -p keyveil-daemon --bin keyveild
cargo build -j1 --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
nix shell nixpkgs#sway nixpkgs#libxkbcommon -c poc/target/debug/wayland target/debug/keyveil-pinentry --pinentry target/debug/keyveild
```

[再入力欄で文字が入らない問題](https://github.com/T4ko0522/keyveil/issues/62)を仮想キーボードで再現。修正後は不一致に続いてキーボードだけで入力し直し、確認状態、データ、成功の順に受信した。同一プロセスで次の入力中に模擬ロックすると取消だけが返り、RESET 後の入力は新しい値だけだった。

## microvm.nix での連続要求

x86_64 Linux と KVM を使う。リポジトリのルートで `nix develop` に入り、[ゲスト定義](../../../poc/agent/vm/default.nix)に渡すバイナリをビルドしてから[試験](../../../poc/agent/tests/microvm.rs)を実行する。

```sh
cargo build --locked -j1 -p keyveil-cli --bin keyveil -p keyveil-daemon --bin keyveild \
  -p keyveil-credentials --bin keyveil-pinentry --bin keyveil-ssh-askpass \
  --bin keyveil-git-askpass --bin keyveil-sudo-askpass --bin keyveil-polkit-agent \
  --bin keyveil-systemd-agent -p keyveil-plugin-age --bin keyveil-plugin-age \
  -p keyveil-plugin-pkcs11 --bin keyveil-plugin-pkcs11
cargo test --locked -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc \
  --test microvm secret_inputs_are_isolated_across_requests -- --ignored --nocapture
```

ゲスト内の Sway に仮想キーボードを接続し、入力前後で欄内の明るい画素数が増えたことを確認してから送信、Escape、logind の Lock 通知、応答先の切断を試す。各操作に続けて別の要求を送る。外部ネットワーク、ホストとの共有ディレクトリ、実トークンは使わない。age ・ PKCS#11 ・ PIV の呼び出し元には試験用の Rust プログラムを使う。

2026-12-25 に最終版の VM を 2 回起動し、いずれも 9 経路で計 76 要求と journal の検査が完了した。

- Pinentry、SSH ・ Git ・ sudo AskPass、age、PKCS#11、PIV、systemd ユーザー問い合わせは各 8 要求。送信時は入力した値だけが返り、取消・ロック・切断後の次の応答に前の値は混ざらなかった。Pinentry は応答先の切断まで同じ Assuan 接続を使用した。systemd では、要求の期限 90 秒に対して子の回収まで 45 秒未満で完了し、同じ監視プロセスで次の問い合わせに応答した。
- Polkit は同じエージェントで 12 要求。正答を入力して送信、取消、ロック、`pkexec` 終了を試した。各操作の直後に別の誤答が拒否され、続く正答で再認証できた。正答を送信した場合だけ `id -u` が root を示し、毎回、会話用の子が回収された。

入力中のヘルパーと systemd ・ Polkit の親子で core の両上限が 0 になり、同じ UID からの `/proc/PID/exe` 参照が拒否された。診断出力、ゲストの journal、シリアル出力にダミー値はなかった。ロックは logind の通知を使い、ロック画面自体は検証していない。
