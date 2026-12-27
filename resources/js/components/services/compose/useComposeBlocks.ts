import { useEffect, useRef, useState } from 'react';

import type { ServiceTexts } from '@/components/services/useServiceTexts';
import { postJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import type { ComposeAnswer, ComposeBlock, ComposeChange } from '@/types/compose';

/** Typing stops this long before the hub reads the file again. */
const PAUSE = 500;

/** What the hub reads in a Compose file. */
export interface Read {
    blocks: ComposeBlock[];
    warnings: string[];
    /** Why the file can't be deployed. */
    error: string | null;
    /** The file can't be read as it is now, so these are the services it had before. */
    stale?: boolean;
}

type Texts = Pick<ComposeAnswer, 'compose' | 'env'>;

/** Asks the hub for a change of a Compose file. It stores nothing. */
export const composeEdit = (service: string, texts: Texts, change: ComposeChange, headers?: Record<string, string>) =>
    postJson<ComposeAnswer>(`/services/${service}/compose-edits`, { ...texts, ...change }, headers);

/**
 * What to show for a file being typed: a file that can't be read at the moment keeps the services it
 * had, with what is wrong with it.
 */
export function readAfter(before: Read, { compose, blocks, warnings, error }: ComposeAnswer): Read {
    const unreadable = error !== null && blocks.length === 0 && compose.trim() !== '';

    return { blocks: unreadable ? before.blocks : blocks, warnings, error, stale: unreadable };
}

/** The services of the Compose file in the editor, read by the hub while it is typed. */
export function useComposeBlocks({
    service,
    texts: { compose, env, dirty, setCompose, setEnv },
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
    const [read, setRead] = useState<(Read & Texts) | null>(null);
    const edited = dirty.compose || dirty.env;
    const shown = edited && read ? read : saved;
    const last = useRef(shown);
    useEffect(() => {
        last.current = shown;
    });

    const answered = read?.compose === compose && read.env === env;
    useEffect(() => {
        if (!active || !edited || answered) return;
        let current = true;
        const wait = setTimeout(() => {
            composeEdit(service, { compose, env }, { change: 'none' }, { [POLL_HEADER]: '1' })
                .then((answer) => current && setRead({ ...readAfter(last.current, answer), compose, env }))
                // The next change asks again, and so does a save.
                .catch(() => undefined);
        }, PAUSE);
        return () => {
            current = false;
            clearTimeout(wait);
        };
    }, [service, compose, env, edited, answered, active]);

    return {
        ...shown,
        /** Puts a changed file into the editor; only a new database changes the environment too. */
        apply: (answer: ComposeAnswer, withEnv = false) => {
            setCompose(answer.compose, 'edit');
            if (withEnv) setEnv(answer.env, 'edit');
            const { blocks, warnings, error } = answer;
            setRead({ blocks, warnings, error, compose: answer.compose, env: withEnv ? answer.env : env });
        },
    };
}

export type ComposeBlocks = ReturnType<typeof useComposeBlocks>;
