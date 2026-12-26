// An own value may be a text: "OK", "LOW", or "#" when its equation has no
// valid result. Where a number is needed (a gauge, a line, a recording) every
// text is shown as "#". "-" is something else: there is no data.
import type { LiveRow } from "../api";

export const NO_NUMBER = "#";

// The keys of the manufacturer and imported values, above those of the
// standard PIDs (PACK_KEY_BASE).
const OWN_KEYS = 0x100000;

/** Whether this reading of an own value is no number, although there is one. */
export const notANumber = (row: LiveRow): boolean => row.pid >= OWN_KEYS && !!row.text && (row.text === NO_NUMBER || !row.reason);
