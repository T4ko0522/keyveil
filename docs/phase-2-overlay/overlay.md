# Rune UI

`crates/overlay` は認証から独立した表示状態と Rune 描画を提供する。`ui::launch` の呼び出し元が表示権を管理し、失った場合はハンドルを閉じる。描画完了は `after_presented` で確認し、時刻なしを実行許可に変換しない。

## 検証とプレビュー

`nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --bar --demo` で、タッチ待ちから成功表示の収納までを模擬再生する。認証やコマンド実行は行わない。

Nix パッケージでは `nix run .#preview -- --scene agent --snap /tmp/keyveil-agent.png` でフォントを含む画像を出力する。

`nix develop -c cargo test -p keyveil-overlay --features rune-ui --test state` で要求世代、取消、手動折りたたみ、Esc、SecretInput の消去、Rune Runtime のボタン操作と詳細スクロールを検証する。

`nix develop -c cargo test -p keyveil-overlay --features rune-ui --lib shell_colors` で日本語を含むコマンドの全文と省略時の色範囲を確認する。

```sh
nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --scene long --snap /tmp/keyveil-long.png
```

scene は touch、check、agent、secret、confirm、collapsed、countdown、running、success、error、unknown、english、long、expanded。認証やコマンドは起動しない。[AI Sudo](assets/agent-cpu.png) と [30 引数の日英混在文](assets/long-cpu.png) を CPU 描画し、視覚確認した。開発シェル外の Nix パッケージの結果は [P13](../poc/p13-performance/implementation.md) を参照。通常の UI は LINE Seed JP Regular、コマンドは PlemolJP Regular を使う。開発シェルと Nix パッケージがそれぞれ `KEYVEIL_FONT` と `KEYVEIL_CODE_FONT` にフォントファイルを設定し、プレビューとネイティブで共有する。

## 実装と制約

カプセルは状態に応じて高さが変わり、Rune の spring motion を適用する。指紋とチェックは SVG。タッチ確認だけでチェックと確認済みの案内へ切り替え、待機消失では切り替えない。カウントダウン、実行中の経過秒、確認済み成功の 1.5 秒後の終了を時計で更新する。結果不明と失敗は残す。

詳細の `+` を選択した場合だけ本文でスクロールを受け付ける。本文は折り返す。秘密入力は Rune SecretInput を使用し、折りたたみと閉じる操作で消去する。送信アダプターは実装しない。

ネイティブ設定は上辺中央、余白 0、幅 644、部分入力、on-demand キーボード。設定の `[overlay]` で `output` に出力名を指定できる。未設定・未接続時はコンポジターに配置を委ね、指定先の再接続で [表示を戻す](../poc/p02-layer-shell/implementation.md)。指紋からチェックへはクロスフェードを適用する。プレビューの成功表示は模擬状態のみ。

連続フレームで [指紋からチェック](assets/keyveil-touch-strip.png)、[カウントダウン](assets/keyveil-countdown-strip.png)、[経過時間](assets/keyveil-running-strip.png)、[成功後の非表示](assets/keyveil-success-strip.png) を視覚確認した。

## 入力欄と可変幅の仕上げ

秘密入力は高さ 116 のカプセル内に背景付きの入力欄を設け、`secret` scene ではダミー文字列をマスクして描画する。詳細が空なら `+` を表示しない。短い通知と折りたたみは幅 380 に縮小し、中央位置を保つ。長い見出しは省略し、操作ボタンを画面内に残す。`confirm` scene の OK はプレビューを閉じるだけで認証や実行を許可しない。`collapsed` scene で折りたたみ表示を再現できる。

追加後、対象限定の Rune Runtime テスト 13 件が成功。`cargo fmt -p keyveil-overlay` を実行した。

バー対応前の CPU 画像は [秘密入力](assets/secret-final.png)、[確認](assets/confirm-final.png)、[短い通知](assets/touch-final.png)、[折りたたみ](assets/collapsed-final.png)、[長い見出しと引数](assets/long-final.png) を保存して視覚確認した。見出し幅を固定し、コンパクト表示でも閉じる操作を維持する。折りたたみ画像は `--scene collapsed --at 1 --snap` で描画した。

## バーに重ねる表示

Wayland layer-shell の Overlay 層で `ExclusiveZone::Ignore` を指定し、バーの予約領域を含む画面上端に配置する。既定背景は不透明な黒。上端の逆カーブは展開時に左右各 20、コンパクト時に各 8 論理ピクセルとし、テーマの角丸半径を上限とする。上端から 20 論理ピクセルの位置にボタンの中心を固定し、下方向に展開する。バー自体が Overlay 層にある場合、前後関係はコンポジターに依存する。

`nix run .#preview -- --bar --scene agent --at 1 --snap /tmp/keyveil-bar.png` で模擬バーを描画する。`--bar` は先頭に指定する。[展開](assets/keyveil-bar-agent.png) と [折りたたみ](assets/keyveil-bar-collapsed.png) は CPU 描画で確認した。

## コマンドの表示

コードブロックは Rune Kit の組み込み Bash ハイライターと暗色テーマを使う。省略時も展開時も構文をグレーの濃淡で示す。シェルによる解釈や実行は行わない。

展開時と折りたたみ時はモデル名の左にハーネス、プロバイダーの順でロゴを並べ、詳細を開いても名称は表示しない。申告・推定の表示は残す。未対応・不明は `?` を使う。ロゴには状態色を重ねず、単色の `currentColor` だけを黒背景用の白で描く。

[Gemini CLI](https://geminicli.com/brand-kit/)、[OpenCode](https://opencode.ai/brand)、[OpenRouter](https://openrouter.ai/brand/)、[LM Studio](https://lmstudio.ai/brand) は各社の配布 SVG、[Google](https://commons.wikimedia.org/wiki/File:Google_Favicon_2025.svg) はグラデーション版を使用する。その他は [Lobe Icons](https://github.com/lobehub/lobe-icons) 1.107.0 の SVG と [MIT ライセンス](../../crates/overlay/assets/lobe/LICENSE) を同梱する。

ロゴの確認用に `--scene` で `codex`、`claude`、`gemini`、`router`、`ollama`、`lmstudio`、`azure`、`deepseek` を選べる。このプレビューでは見出しにプロバイダー名を表示する。

[短いコマンド](assets/keyveil-bar-agent.png) は全文を表示する。長い場合は [先頭と省略記号](assets/keyveil-bar-long.png) を表示し、ブロック右端の下向きアイコンで [全文](assets/keyveil-bar-expanded.png) を折り返してスクロールできる。上向きアイコンまたはノッチの折りたたみで省略表示に戻る。プレビューは `--bar --scene long` と `--bar --scene expanded` で確認できる。

## フォントの配布

[LINE Seed JP](https://seed.line.me/index_jp.html) と [PlemolJP 3.1.0](https://github.com/yuru7/PlemolJP/blob/v3.1.0/LICENSE) は SIL OFL 1.1。Regular を改変せずに使用し、[OFL 第 2 項](https://openfontlicense.org/open-font-license-official-text/) に従って著作権表示とライセンスを同梱する。書体の変更は不要。

本体とプレビューの `share/licenses/keyveil/fonts/` から各文書を参照できる。LINE Seed JP は公式 ZIP の OFL.txt を使用する。[その他の通知](../../nix/font-licenses/) は PlemolJP とその素材の Hack、Nerd Fonts、Rune の Inter、IBM Plex Mono に対応する。フォントや Rune の更新時は配布元の文書と照合する。
