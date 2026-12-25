// ./src/lib/drafts.ts
/* Text fields that show a live setting: follow the setting until the person types, then leave their text alone. */

export interface Draft {
  /** What the field shows. */
  text: string;
  /** The live value it was last filled from. */
  seeded: string;
}

/**
 * The draft after a fresh read of the setting. `switched` means the values now belong to another account, so text
 * typed for the previous one is dropped: saving it would apply one account's setting to another.
 */
export function followLive(draft: Draft, live: string, switched: boolean): Draft {
  const untouched = draft.text === draft.seeded;
  return { text: untouched || switched ? live : draft.text, seeded: live };
}
