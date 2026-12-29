# Rune UI

`crates/overlay` は認証から独立した表示状態と Rune 描画を提供する。`ui::launch` の呼び出し元が表示権を管理し、失った場合はハンドルを閉じる。描画完了は `after_presented` で確認し、時刻なしを実行許可に変換しない。

## 表示の確認

`keyveil preview --scene plan --at 1 --snap plan.png` で認証や実行を伴わない模擬画像を保存できる。`waiting` は待機、`hover` は一時展開、`keyboard` は Caps Lock と配列名、`secret` は状態不明時の入力欄を表示する。

`keyveil focus` の成功は daemon が要求を受け付けたことを表す。明示操作時だけ排他的入力を要求する。入力先を背面に戻すにはパネルを折りたたむか閉じる。

## 表示設定と操作

- [x] ホバーによる一時展開と、ショートカットによる展開・フォーカス要求を分ける。背面への入力透過、離脱時の復帰、秘密入力の消去を検証する。
- [x] [Sway でのショートカット操作後の入力先](../adr/0001-shortcut-focus.md)を決定し、選んだ方式で検証する。
- [x] [常駐処理](../phase-3-daemon/daemon.md) から待機件数を受け取り、タッチ待ちの経過時間と期限のリングを描画する。期限不明時にリングが出ず、起動カウントダウンと独立に進むことを確認する。
- [x] モニター別設定と要求開始時の作業モニター選択を追加する。全画面時の表示制御を出力切替・再展開時にも適用し、非表示中は起動カウントダウンが進まないことを検証する。
- [x] 秘密入力中の Caps Lock 警告とキーボード配列を実装し、入力途中の切替と状態を取得できない場合を確認する。
- [x] 既存の模擬画面を `keyveil preview` から選択できるようにし、認証元や sudo を起動せずに追加状態を再現する。

ローカルの [AI Sudo](../../crates/cli/src/display/local/broker/server.rs) と[認可サービスの入力画面](../../crates/credentials/src/bin/broker/render.rs)は、`[theme]` と `[overlay]` に既定値を使う。依頼元の全画面時の非表示設定も適用しない。

`[theme]` の `scale` は UI 全体の倍率（0.5〜2.0、既定 1.0）。`width` と `font_size` を基準に、余白やアイコン、入力欄も同じ倍率で表示する。

`[overlay]` の `follow_active_output = true` で要求開始時の作業出力を選ぶ。`output` の固定指定を優先する。`hide_on_fullscreen = true` は全画面または判定不能の間、表示を保留する。`[overlay.monitors."DP-1"]` で出力ごとに `scale`、`width`、`font_size`、`hide_on_fullscreen` を上書きできる。

## 検証とプレビュー

`nix run .#preview -- --overlay agent` で Wayland の画面上端に模擬の AI Sudo 要求を表示する。`agent` を `touch` に替えるとタッチ通知になる。どちらも「×」で閉じるまで待機し、認証やコマンド実行は行わない。

`nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --bar --demo` で、タッチ待ちから成功表示の収納までを模擬再生する。認証やコマンド実行は行わない。

Nix パッケージでは `nix run .#preview -- --scene agent --snap /tmp/keyveil-agent.png` でフォントを含む画像を出力する。

`nix develop -c cargo test -p keyveil-overlay --features rune-ui --test state` で要求世代、取消、手動折りたたみ、Esc、SecretInput の消去、Rune Runtime のボタン操作と詳細スクロールを検証する。

`nix develop -c cargo test -p keyveil-overlay --features rune-ui --lib shell_colors` で日本語を含むコマンドの全文と省略時に Bash の構文色が残ることを確認する。

Wayland ではボタン、入力欄、選択できる本文とコード、スクロール可能な詳細欄と展開したコマンド欄、折りたたみ用のヘッダーを入力対象にする。Niri でボタンの入力領域を確認した。

```sh
nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --scene long --snap /tmp/keyveil-long.png
```

`--scene` には `touch`、`agent`、`secret`、`confirm`、`collapsed`、`long`、`expanded` などの[模擬画面](../../crates/overlay/src/preview.rs)を指定できる。認証やコマンドは起動しない。[AI Sudo](assets/agent-cpu.png) と [30 引数の日英混在文](assets/long-cpu.png) を CPU 描画し、視覚確認した。開発シェル外の Nix パッケージの結果は [P13](../poc/p13-performance/implementation.md) を参照。通常の UI は IBM Plex Sans JP Regular、コマンドは OpenMono Regular を使う。開発シェルと Nix パッケージがそれぞれ `KEYVEIL_FONT` と `KEYVEIL_CODE_FONT` にフォントファイルを設定し、プレビューとネイティブで共有する。

`keyveil preview --scene agent-password` で AI Sudo の入力欄を確認できる。方式の行を省く YubiKey 専用画面は `agent-yubikey`、どちらか一方は `agent-either`、両方の案内と nh の入力欄は `nh-password` を指定する。いずれも[表示設定](../phase-4-agent-sudo/agent-sudo.md#認証方式の表示と入力)ごとの模擬画面で、実際の認証は行わない。

## 実装と制約

カプセルは状態に応じて高さが変わり、Rune の spring motion を適用する。指紋とチェックは SVG。回答の送信、カード操作の完了、タッチ確認、通常の sudo の待機終了は青いチェックと「完了」を表示する。カウントダウンと実行中の経過秒を更新し、[結果の表示時間](../../spec.md#完了マークの使い分け)に合わせて退場する。PIN ロックなどの警告は手動で閉じる。

本文とコードはドラッグで範囲選択、ダブルクリックで単語選択し、Ctrl+C でコピーできる。コピーボタンは省略中でも全文をコピーする。展開・縮小ボタンはその右に置き、両方のサイズをパネル幅と文字サイズに合わせる。ヘッダーを上に 16 px 以上ドラッグして離すと折りたたむ。詳細欄は折り返した本文が収まらない場合だけ、直接スクロールできる。秘密入力は Rune SecretInput を使用し、折りたたみと閉じる操作で消去する。送信アダプターは実装しない。

標準倍率では上辺中央、余白 0、展開幅 604、装飾を含むサーフェス幅 644。操作領域だけで入力を受け、通常のキーボード入力は on-demand を使う。設定の `[overlay]` で `output` に出力名を指定できる。未設定・未接続時はコンポジターに配置を委ね、指定先の再接続で [表示を戻す](../poc/p02-layer-shell/implementation.md)。指紋からチェックへはクロスフェードを適用する。プレビューの成功表示は模擬状態のみ。

連続フレームで [指紋からチェック](assets/keyveil-touch-strip.png)、[カウントダウン](assets/keyveil-countdown-strip.png)、[経過時間](assets/keyveil-running-strip.png)、[成功後の非表示](assets/keyveil-success-strip.png) を視覚確認した。

## 入力欄と可変幅の仕上げ

秘密入力は高さ 116 のカプセル内に背景付きの入力欄を設け、`secret` scene ではダミー文字列をマスクして描画する。短い通知と折りたたみは幅 380 に縮小し、中央位置を保つ。見出しはアイコンと操作ボタンを除いた幅に収まらない場合だけ末尾を省略する。`confirm` scene の OK はプレビューを閉じるだけで認証や実行を許可しない。`collapsed` scene で折りたたみ表示を再現できる。

追加後、対象限定の Rune Runtime テスト 13 件が成功。`cargo fmt -p keyveil-overlay` を実行した。

バー対応前の CPU 画像は [秘密入力](assets/secret-final.png)、[確認](assets/confirm-final.png)、[短い通知](assets/touch-final.png)、[折りたたみ](assets/collapsed-final.png)、[長い見出しと引数](assets/long-final.png) を保存して視覚確認した。見出し幅を固定し、コンパクト表示でも閉じる操作を維持する。折りたたみ画像は `--scene collapsed --at 1 --snap` で描画した。

## バーに重ねる表示

Wayland layer-shell の Overlay 層で `ExclusiveZone::Ignore` を指定し、バーの予約領域を含む画面上端に配置する。既定背景は不透明な黒。上端の逆カーブは展開時に左右各 20、コンパクト時に各 8 論理ピクセルとし、テーマの角丸半径を上限とする。上端から 20 論理ピクセルの位置にボタンの中心を固定し、下方向に展開する。バー自体が Overlay 層にある場合、前後関係はコンポジターに依存する。

`nix run .#preview -- --bar --scene agent --at 1 --snap /tmp/keyveil-bar.png` で模擬バーを描画する。`--bar` は先頭に指定する。[展開](assets/keyveil-bar-agent.png) と [折りたたみ](assets/keyveil-bar-collapsed.png) は CPU 描画で確認した。

## コマンドの表示

コードブロックは Rune Kit の組み込み Bash ハイライターと暗色テーマを使う。シェルによる解釈や実行は行わない。

[nh の実行時](../../plugin/nh/README.md)は表示サービスが昇格用の sudo コマンドを主表示にし、元の起動コマンドを差分欄に添える。プレビューでは元のコマンドと昇格用コマンドの切り替えを模擬する。`--scene nh` で作業場所、Git ブランチ、パッケージ差分と `nh os switch` を確認できる。`--scene nh-version` はバージョン更新とサイズ・経過時間、`--scene nh-flake` は Flake を指定した例、`--scene nh-expanded` は展開した例。いずれも模擬データを使う。

展開時と折りたたみ時はモデル名の左にハーネス、プロバイダーの順でロゴを並べ、名称は表示しない。接続先が OpenCode の場合は、DeepSeek や Kimi などの対応モデルに限り、右側にモデルのブランドロゴを表示する。接続先の記録は変えない。専用表示サービスは受け取った情報を[申告として表示する](../phase-4-agent-sudo/identity.md)。失敗時はモデル名を残し、その右に失敗ステータスを表示する。未対応・不明は `?` を使う。ロゴには状態色を重ねず、単色の `currentColor` だけを黒背景用の白で描く。

[Gemini CLI](https://geminicli.com/brand-kit/)、[OpenCode](https://opencode.ai/brand)、[OpenRouter](https://openrouter.ai/brand/)、[LM Studio](https://lmstudio.ai/brand) は各社の配布 SVG、[Google](https://commons.wikimedia.org/wiki/File:Google_Favicon_2025.svg) はグラデーション版を使用する。その他は [Lobe Icons](https://github.com/lobehub/lobe-icons) 1.107.0 の SVG と [MIT ライセンス](../../crates/overlay/assets/lobe/LICENSE) を同梱する。

ロゴの確認用に `--scene` で `codex`、`claude`、`gemini`、`router`、`ollama`、`lmstudio`、`azure`、`deepseek` を選べる。このプレビューでは見出しにプロバイダー名を表示する。

[短いコマンド](assets/keyveil-bar-agent.png) は全文を表示する。長い場合は [先頭と省略記号](assets/keyveil-bar-long.png) を表示し、ブロック右端の下向きアイコンで [全文](assets/keyveil-bar-expanded.png) を折り返してスクロールできる。上向きアイコンまたはノッチの折りたたみで省略表示に戻る。プレビューは `--bar --scene long` と `--bar --scene expanded` で確認できる。

## フォントの配布

[IBM Plex Sans JP](https://fonts.google.com/specimen/IBM+Plex+Sans+JP) と [OpenMono](https://openmono.com/) は SIL OFL 1.1。Regular を改変せずに使用し、配布元の OFL.txt を同梱する。

本体とプレビューの `share/licenses/keyveil/fonts/` から両書体と [Rune の Inter、IBM Plex Mono](../../nix/font-licenses/) のライセンスを参照できる。

[キー着脱 #34](https://github.com/T4ko0522/keyveil/issues/34) を実装。要求中は Yubico の USB デバイス数を 250 ms ごとに比較し、増減を 1.5 秒表示する。初回・監視復帰時・非表示中の抑制をテストした。同じ観測間隔内の同数の入れ替えは検出できない。

## コンポジターのキーバインド

以下のキーバインドとキーなし入力の試験は[認可移行](../adr/0004-broker-trust-boundary.md)前の記録。現行の [SSH ・ Pinentry](../phase-5-credentials/credentials.md) と [sudo AskPass](../phase-6-desktop/desktop.md#sudo-の応答先) は、デスクトップからの直接起動では応答しない。

隔離検証は `poc/target/debug/wayland target/debug/keyveil-ssh-askpass --hyprland --shortcut` と、`--hyprland` を `--niri` に替えた呼び出しを使う。Hyprland は KWin の仮想出力と仮想キーボード、Niri は Xvfb と xdotool を必要とする。Niri の追加ライブラリ探索先は [既存の隔離手順](../poc/p02-layer-shell/implementation.md)に従う。`TMPDIR=/dev/shm` は Nix シェルに入った後の実行環境に指定する。

専用の F12 バインドから実 CLI を起動し、要求なしは終了コード 1、表示中は 0 とキーボードの enter、模擬スリープ中は 1 を確認する。実機のキーバインド設定と物理入力は対象外。

## キーのない環境での入力

`poc/target/debug/wayland` に対象バイナリ、`--askpass --clipboard --password-only` を指定する。Sway 1.12 と foot、grim、libxkbcommon、wl-clipboard、bubblewrap が必要。実行時は bubblewrap の `--unshare-user --bind / / --dev /dev --tmpfs /sys --die-with-parent` で専用のデバイスと空の sysfs を用意する。Sway は `sway-unwrapped` の実行ファイルを PATH の先頭で選ぶ。検証は `/sys` にエントリーがあれば開始を拒否する。

sudo AskPass、SSH AskPass、Pinentry をそれぞれ直接起動し、各 4 要求で Esc 取消、新規入力、模擬 logind のロックによる破棄、次の要求の新規入力を確認した。取消とロックでは入力値を返さず、復旧後は今回の値だけを返した。クリップボードと primary selection は変わらず、表示権返却後のフォーカス要求は拒否された。

USB とキーの着脱を観測できる sysfs は公開しない。キーの実機状態に依存せず、タッチを要求しない入力要求が完了した。PAM 認証、GPG の鍵操作、SSH サーバーへのログインはこの試験の対象外。
