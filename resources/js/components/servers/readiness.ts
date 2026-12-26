const problems: Record<string, string> = { new: 'not set up', unreachable: 'unreachable at its last check' };

/** Why nothing can be put on a server with this status, in the words a list of choices has room for. */
export const notReady = (status: string): string | null => problems[status] ?? null;
