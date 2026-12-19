# Rune UI

`crates/overlay` は認証から独立した表示状態と Rune 描画を提供する。`ui::launch` の呼び出し元が表示権を管理し、失った場合はハンドルを閉じる。描画完了は `after_presented` で確認し、時刻なしを実行許可に変換しない。

## 検証とプレビュー

Nix パッケージでは `nix run .#preview -- --scene agent --snap /tmp/keyveil-agent.png` でフォントを含む画像を出力する。

`nix develop -c cargo test -p keyveil-overlay --features rune-ui --test state` で要求世代、取消、手動折りたたみ、Esc、SecretInput の消去、Rune Runtime のボタン操作と詳細スクロールを検証する。

```sh
KEYVEIL_FONT="$(fc-match -f '%{file}' 'Noto Sans CJK JP')" nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --scene long --snap /tmp/keyveil-long.png
```

scene は touch、check、agent、secret、confirm、collapsed、countdown、running、success、error、unknown、english、long。認証やコマンドは起動しない。[AI Sudo](assets/agent-cpu.png) と [30 引数の日英混在文](assets/long-cpu.png) を CPU 描画し、視覚確認した。開発シェル外の Nix パッケージの結果は [P13](../poc/p13-performance/implementation.md) を参照。既定フォントの日本語欠字は `KEYVEIL_FONT` の明示供給で解消する。同じフォント供給をネイティブにも使う。

## 実装と制約

カプセルは状態に応じて高さが変わり、Rune の spring motion を適用する。指紋とチェックは SVG。タッチ確認だけでチェックと確認済みの案内へ切り替え、待機消失では切り替えない。カウントダウン、実行中の経過秒、確認済み成功の 1.5 秒後の終了を時計で更新する。結果不明と失敗は残す。

詳細の `+` を選択した場合だけ本文でスクロールを受け付ける。本文は折り返す。秘密入力は Rune SecretInput を使用し、折りたたみと閉じる操作で消去する。送信アダプターは実装しない。

ネイティブ設定は上辺、余白 12、幅 620、部分入力、on-demand キーボード。入力透過、複数出力、実表示完了、フォーカス解除は実機未検証。指紋からチェックへはクロスフェードを適用する。プレビューの成功表示は模擬状態のみ。

連続フレームで [指紋からチェック](assets/keyveil-touch-strip.png)、[カウントダウン](assets/keyveil-countdown-strip.png)、[経過時間](assets/keyveil-running-strip.png)、[成功後の非表示](assets/keyveil-success-strip.png) を視覚確認した。

## 入力欄と可変幅の仕上げ

秘密入力は高さ 160 のカプセル内に背景付きの入力欄を設け、`secret` scene ではダミー文字列をマスクして描画する。詳細が空なら `+` を表示しない。短い通知と折りたたみは幅 380 に縮小し、中央位置を保つ。長い見出しは省略し、操作ボタンを画面内に残す。`confirm` scene の OK はプレビューを閉じるだけで認証や実行を許可しない。`collapsed` scene で折りたたみ表示を再現できる。

追加後、対象限定の Rune Runtime テスト 13 件が成功。`cargo fmt -p keyveil-overlay` を実行した。

仕上げ後の CPU 画像は [秘密入力](assets/secret-final.png)、[確認](assets/confirm-final.png)、[短い通知](assets/touch-final.png)、[折りたたみ](assets/collapsed-final.png)、[長い見出しと引数](assets/long-final.png) を保存して視覚確認した。見出し幅を固定し、コンパクト表示でも閉じる操作を維持する。折りたたみ画像は `--scene collapsed --at 1 --snap` で描画した。
