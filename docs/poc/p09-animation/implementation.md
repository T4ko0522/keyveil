# P09　Rune アニメーションの検証

2026-12-19、[プレビュー手順](../../phase-2-overlay/overlay.md) で agent と long を CPU 描画した。開発シェルではフォント未指定時に日本語が欠字となり、Noto Sans CJK JP の明示指定で解消した。

- `--scene check --frames 61 --fps 60 --every 20 --scale 1 --cols 4 --strip /tmp/keyveil-touch-strip.png` で指紋からチェックへのクロスフェードを確認した。
- countdown、running、success は `--frames 4 --fps 1 --every 1` で 3→2→1→0、経過 0→3 秒、成功後の非表示を確認した。

成功後に再描画を要求しない問題を修正し、非表示を再確認した。実機のフレーム提示順は未確認。

[仮想 2 出力での切替](../p03-input-region/implementation.md#仮想-2-出力での切替)に続き、仮想ポインターで折りたたみ、ホバーでの一時展開、離脱後の復帰を画素数で確認した。Wayland の入力領域更新は Nix 版 38 回、全画面切替を含む debug 版 39 回。ヘッダー幅はそれぞれ 36 種類、34 種類で、矩形はすべてサーフェス内に収まった。

同じ Sway 1.12 の仮想 2 出力で `poc/target/debug/wayland target/debug/keyveil-preview` を実行した。折りたたみ途中の高さ 20 px で、x=340 のクリックは背面の foot、x=640 はパネルに 6 組とも届いた。境界が通過する x=400 では、幅 524 px でパネル、448 px で foot が受信した。同一クライアント内で同じシリアルの押下は 1 回と数えた。幅は各クライアントの押下受信時刻に先立つ最後の入力領域更新から求めた。各フレームの実際の提示時刻とは照合していない。
