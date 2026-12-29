import { call } from "../api";

// A line for the history in a problem report: texts of the program only.
export const noteStep = (text: string): void => void call("note_step", { text }).catch(() => undefined);
