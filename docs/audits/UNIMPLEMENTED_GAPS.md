# Hirari 現行ギャップ一覧

このページは、現在の公開版に残る未接続・未検証項目だけを扱う正本です。
過去の監査結果は [`archive/UNIMPLEMENTED_GAPS_2026-08-11.md`](../archive/UNIMPLEMENTED_GAPS_2026-08-11.md) に保存しています。

## 外部環境に依存する項目

- 実オーディオデバイスの全機種マトリクス検証
- Windows ASIOバックエンドの実機検証
- 第三者VST3/AU/CLAPの網羅的互換性
- ネイティブプラグインGUI埋め込み
- ARA2パートナープラグイン連携
- Dolby Atmos等の外部レンダラー連携

## 環境内で実施した検証（2026-12-13、Linux開発ホスト）

実機の代替としてこの環境でできる範囲の検証結果（`#[ignore]` テストとして実装済み、`--ignored` で明示実行）:

- 長時間安定性（部分）: オフラインcoreで同一プロジェクトを48回連続バウンスし、全て成功・出力長不変・ウォームアップ後のRSS増加 8 kB（`long_session_bounce_soak_is_stable`）。
- MIDIデバイス列挙: ALSAの実エンドポイント（Midi Through Port-0 入出力2件）を列挙できることを確認（`host_devices_enumerate_on_this_machine`）。
- JACK実ストリーム: PipeWire上のJACK duplexテスト（再生＋録音入力をエンジン経由で搬送）が同ホストで通過（`jack_duplex_carries_engine_playback_and_recording_input`、ignored・単独実行）。
- オーディオカタログ列挙: 上記プローブでは空を返すが、これは `cfg(test)` のLinux向けにエンジン生成が意図的にデバイス起動を抑制するため（`engine_native.rs` の `!cfg!(all(test, target_os = "linux"))`）であり、バックエンド故障ではないことを確認済み。
- 譜面PDF出力: 第540弾でEXPORT PDFを追加し、Linuxスライスで実譜面入りのPDFを生成して検証した。`pdfinfo` は1ページ・960x390pts・PDF 1.4・44,726 bytesと報告し、`pdftoppm` で正立描画を確認した。埋め込みは3倍ラスター画像であり、ベクター組版・ページ分割ではない。

Windows ASIO・第三者プラグイン網羅・ARAパートナー製品・実オーディオデバイスでの録音再生は引き続き未検証。

## 製品化前に必要な確認

- 長時間・大規模プロジェクトの安定性測定
- UIから全Core機能を操作する統合確認
- JavaScriptコマンドREPLは未提供。Advancedの旧Console表示にあった架空の実行ログ、固定Bridgeアドレス、未実行のプラグイン走査表示は撤去し、現在は実ランタイム診断を表示する。未計測のメモリ使用量は表示しない。
- 未保存セッションの起動時復旧UIと保存済みプロジェクトの自動保存を接続済み。通常の自動・手動・別名保存と復旧トランザクション内の「復旧して別名保存」は、スナップショット収集後のシリアライズ・ディスク公開を直列ワーカーへ移した。自動保存の差分判定では集約JSONの二重生成とMIDIノートJSON化を除き、ネイティブレイアウトJSONのCXX境界越しの複製も避けた。保存スナップショット構築もレイアウトJSONを初回世代確認と共有するが、Core状態走査と最終整合性確認、復旧チェックポイントの作成・Core復元・UI再水和はUIスレッドに残る。再起動後復元、クラッシュ・電源断時の整合性は実機未検証。
- 実機I/Oを含む録音・再生・書き出しの回帰テスト

機械可読な判定は `engine_capabilities_json()` の `status` と
`verification` を参照してください。`implemented` はエンジン契約の実装を示しますが、
実機・第三者プラグインでの検証済みを意味しません。
