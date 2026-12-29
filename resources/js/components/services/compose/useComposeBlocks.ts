import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import type { ServiceTexts } from '@/components/services/useServiceTexts';
import { postJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import type { ComposeAnswer, ComposeBlock, ComposeChange } from '@/types/compose';
import type { PortFinding } from '@/types/ports';

/** Typing stops this long before the hub reads the file again, and one that did not answer is asked again. */
const PAUSE = 500;
export const AGAIN = 5000;

const NONE: PortFinding[] = [];

/** What the hub reads in a Compose file. */
export interface Read {
    blocks: ComposeBlock[];
    warnings: string[];
    /** What is against its ports: none while it can't be read, for their lines would be wrong. */
    ports: PortFinding[];
    /** Why the file can't be deployed. */
    error: string | null;
    /** The file can't be read as it is now, so these are the services it had before. */
    stale?: boolean;
}

type Texts = Pick<ComposeAnswer, 'compose' | 'env'>;

/** An answer, the texts it is about, and what else it was given from. */
type Known = Read & Texts & Around;
interface Around {
    /** Goes up when a text is put in by anything but its editor. */
    put: number;
    /** What the hub has against the saved file: something else has changed when this does. */
    against: string;
}

const isAbout = (read: Known | null, { compose, env }: Texts, against: string): read is Known =>
    read?.compose === compose && read.env === env && read.against === against;

/** Asks the hub for a change of a Compose file. It stores nothing. */
export const composeEdit = (service: string, texts: Texts, change: ComposeChange, headers?: Record<string, string>) =>
    postJson<ComposeAnswer>(`/services/${service}/compose-edits`, { ...texts, ...change }, headers);

/**
 * What to show for a file being typed: a file that can't be read at the moment keeps the services it
 * had, with what is wrong with it.
 */
export function readAfter(before: Read, { compose, blocks, warnings, ports, error }: ComposeAnswer): Read {
    const unreadable = error !== null && blocks.length === 0 && compose.trim() !== '';

    return {
        blocks: unreadable ? before.blocks : blocks,
        warnings,
        ports: unreadable ? [] : ports,
        error,
        stale: unreadable,
    };
}

/**
 * What the hub reads in the texts as they are now. An answer that typing has overtaken is no answer:
 * a service opened from it would put the old text back.
 */
export async function readCurrent(
    textsNow: () => Texts,
    known: (texts: Texts) => Read | null,
    ask: (texts: Texts) => Promise<Read>,
): Promise<Read & { compose: string }> {
    for (;;) {
        const { compose, env } = textsNow();
        const read = known({ compose, env }) ?? (await ask({ compose, env }));
        const now = textsNow();
        if (now.compose === compose && now.env === env) return { ...read, compose };
    }
}

/** The services of the Compose file in the editor, read by the hub while it is typed. */
export function useComposeBlocks({
    service,
    texts: { compose, env, revisions, dirty, setCompose, setEnv },
    saved,
    active,
}: {
    service: string;
    texts: ServiceTexts;
    /** What the hub read in the saved file. */
    saved: Read;
    /** Whether anybody sees them. */
    active: boolean;
}) {
    const [read, setRead] = useState<Known | null>(null);
    const edited = dirty.compose || dirty.env;
    // The saved file's findings stay while somebody types on from it, but a draft that was put in is another text.
    const put = revisions.compose + revisions.env;
    const [savedPut, setSavedPut] = useState(edited ? null : put);
    if (!edited && (read || savedPut !== put)) {
        setRead(null);
        setSavedPut(put);
    }
    const against = saved.ports.map(({ message }) => message).join('\n');
    const answered = isAbout(read, { compose, env }, against);
    // A text the hub changed itself came with its answer; any other that is put in is not the one that was read.
    if (edited && answered && read.put !== put) setRead({ ...read, put });
    const judged = read ?? { ...saved, put: savedPut };
    const isJudged = judged.put === put || answered;
    const shown = !edited ? saved : isJudged ? judged : { ...judged, ports: NONE };
    const now = { shown, saved, read, edited, compose, env, put, against };
    const last = useRef(now);
    useLayoutEffect(() => {
        last.current = now;
    });
    const [failures, setFailures] = useState(0);

    const ask = useCallback(
        async (texts: Texts, headers?: Record<string, string>): Promise<Read> => {
            const answer = await composeEdit(service, texts, { change: 'none' }, headers);

            return readAfter(last.current.shown, answer);
        },
        [service],
    );

    useEffect(() => {
        if (!active || !edited || answered) return;
        let current = true;
        const wait = setTimeout(
            () => {
                ask({ compose, env }, { [POLL_HEADER]: '1' })
                    .then((read) => current && setRead({ ...read, compose, env, put, against }))
                    .catch(() => current && setFailures((count) => count + 1));
            },
            failures > 0 ? AGAIN : PAUSE,
        );
        return () => {
            current = false;
            clearTimeout(wait);
        };
    }, [ask, compose, env, edited, answered, active, failures, put, against]);
    useEffect(() => setFailures(0), [compose, env]);

    return {
        ...shown,
        /** The services of the text as it is now, asked for where they aren't known yet. Throws without an answer. */
        current: () =>
            readCurrent(
                () => last.current,
                ({ compose, env }) => {
                    const { edited, saved, read, against } = last.current;
                    if (!edited) return saved;

                    return isAbout(read, { compose, env }, against) ? read : null;
                },
                async (texts) => {
                    const read = await ask(texts);
                    const { compose, env, put, against } = last.current;
                    if (texts.compose === compose && texts.env === env) setRead({ ...read, ...texts, put, against });

                    return read;
                },
            ),
        /** Puts a changed file into the editor; only a new database changes the environment too. */
        apply: (answer: ComposeAnswer, withEnv = false) => {
            setCompose(answer.compose, 'edit');
            if (withEnv) setEnv(answer.env, 'edit');
            const { blocks, warnings, ports, error } = answer;
            const made = { compose: answer.compose, env: withEnv ? answer.env : env };
            setRead({ blocks, warnings, ports, error, ...made, put, against });
        },
    };
}

export type ComposeBlocks = ReturnType<typeof useComposeBlocks>;
