/*
 * Times of day as the screens write them: local wall-clock time, two
 * digits per part.
 */

/** 7 → «07». */
export const pad2 = (value: number) => String(value).padStart(2, "0");

/** «12:02:14», or «12:02» without seconds: the local time of `ms`. */
export function clockTime(ms: number, seconds = true) {
  const date = new Date(ms);
  const time = `${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
  return seconds ? `${time}:${pad2(date.getSeconds())}` : time;
}

const GENITIVE_MONTHS = [
  "января",
  "февраля",
  "марта",
  "апреля",
  "мая",
  "июня",
  "июля",
  "августа",
  "сентября",
  "октября",
  "ноября",
  "декабря",
];

/** «16 декабря»: the local day of `ms`. */
export function dayOfMonth(ms: number) {
  const date = new Date(ms);
  return `${date.getDate()} ${GENITIVE_MONTHS[date.getMonth()]}`;
}

/** «16 декабря, 14:50», local. */
export const dayAndTime = (ms: number) =>
  `${dayOfMonth(ms)}, ${clockTime(ms, false)}`;
