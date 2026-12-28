/**
 * epoch 秒の短い表示。今日なら時刻だけ、それ以外は月日と時分。
 * 履歴（会話・活動）と Chia の巡回時刻で同じ書式にするため、描画側からここを呼ぶ。
 */
export function formatEpochShort(epoch?: number): string {
  if (!epoch || epoch <= 0) return "未記録";
  const d = new Date(epoch * 1000);
  const now = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) return `${hh}:${mm}:${ss}`;
  const mon = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${mon}/${day} ${hh}:${mm}`;
}
