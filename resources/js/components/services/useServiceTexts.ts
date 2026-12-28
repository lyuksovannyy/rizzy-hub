import { router, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';

import { plainBreaks } from '@/lib/editorLines';
import { afterSave, changesToSave, isEdited, takeOver, untouched } from '@/lib/savedText';
import type { LiveText, Saved } from '@/lib/savedText';
import {
    composeKey,
    discardStored,
    dropDraft,
    dropOldDrafts,
    envKey,
    isKept,
    keepDraft,
    namesOf,
    onTrouble,
    openDraft,
    otherDraft,
    showDraft,
    troubleOf,
} from '@/lib/textDraft';
import type { Draft } from '@/lib/textDraft';
import type { SharedProps } from '@/types';

type Part = 'compose' | 'env';

/** What the hub has: the texts as the page got them, with its marks for that state of them. */
export interface SavedTexts {
    compose: string;
    compose_version: string;
    env: string;
    /** The environment sealed by the hub, sent back so a save doesn't undo what changed meanwhile. */
    env_opened: string;
}

interface Texts {
    compose: LiveText;
    env: LiveText;
}

/** Asked again this long after the hub did not answer. */
const AGAIN = 5000;

const both = ({ compose, compose_version, env, env_opened }: SavedTexts): Record<Part, Saved> => ({
    compose: { text: compose, version: compose_version },
    env: { text: env, version: env_opened },
});

/**
 * The Compose file and the environment of a service page, saved or not. What is typed is kept as a
 * draft in this browser until it is saved or discarded; nothing else on the page holds these texts.
 */
export function useServiceTexts({
    service,
    source,
    saved,
}: {
    service: string;
    /** Which Compose file it is, from `sourceOf`. */
    source: string;
    saved: SavedTexts;
}) {
    const account = usePage<SharedProps>().props.auth?.id ?? 0;
    const keys: Record<Part, string> = { compose: composeKey(account, service, source), env: envKey(account, service) };
    const hub = both(saved);

    const [texts, setTexts] = useState<Texts>(() => ({ compose: untouched(hub.compose), env: untouched(hub.env) }));
    /** How often each text was changed by anything but its editor. */
    const [revisions, setRevisions] = useState<Record<Part, number>>({ compose: 0, env: 0 });
    const [at, setAt] = useState<Record<Part, string>>({ compose: '', env: '' });
    /** A draft is still being opened, so what is shown isn't what was typed last. */
    const [opening, setOpening] = useState(() => isKept(keys.compose) || isKept(keys.env));
    const [unanswered, setUnanswered] = useState(false);
    const [lost, setLost] = useState(false);
    const [saving, setSaving] = useState(false);
    const [errors, setErrors] = useState<Partial<Record<Part, string>>>({});
    const [, looked] = useState(0);

    // The newest state for what runs between two renders: an answer of the hub, or a save right after an edit.
    const now = useRef({ texts, keys, hub });
    /** The keys whose drafts have been looked at. Until then nothing of theirs may be overwritten. */
    const ready = useRef(new Set<string>());

    const put = useCallback(
        (
            part: Part,
            next: LiveText,
            /** `shown` is what the editor holds, `at` when a draft that is stored already was typed. */
            {
                shown = now.current.texts[part].text,
                typed = false,
                at,
            }: { shown?: string; typed?: boolean; at?: string } = {},
        ) => {
            const { keys, hub, texts } = now.current;
            now.current.texts = { ...texts, [part]: next };
            setTexts(now.current.texts);
            if (next.text !== shown) setRevisions((counts) => ({ ...counts, [part]: counts[part] + 1 }));
            if (!ready.current.has(keys[part])) return;
            if (!isEdited(next, hub[part])) return dropDraft(keys[part]);

            const when = at ?? new Date().toISOString();
            setAt((times) => ({ ...times, [part]: when }));
            if (at) return;
            const { text, opened } = next;
            const content =
                part === 'compose'
                    ? { service, path: namesOf(source).path, compose: text, compose_opened: opened.version }
                    : { service, env: text, env_opened: opened.version };
            keepDraft(keys[part], content, { at: when, typed });
        },
        [service, source],
    );

    useLayoutEffect(() => {
        const before = now.current.keys;
        now.current = { ...now.current, keys, hub };
        for (const part of ['compose', 'env'] as const) {
            const live = now.current.texts[part];
            // Another source has another draft. The one of the last source stays where it is.
            const next = before[part] === keys[part] ? takeOver(live, hub[part]) : untouched(hub[part]);
            if (before[part] !== keys[part]) {
                ready.current.delete(keys[part]);
                setOpening(isKept(keys[part]));
                setErrors({});
            }
            if (next !== live) put(part, next);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [keys.compose, keys.env, saved.compose, saved.compose_version, saved.env, saved.env_opened]);

    useEffect(() => {
        let current = true;
        let retry: ReturnType<typeof setTimeout>;
        const restore = (part: Part, draft: Draft | 'lost' | null) => {
            ready.current.add(keys[part]);
            if (draft === 'lost') return setLost(true);
            if (!draft) return;
            const { content } = draft;
            const [text, version] =
                part === 'compose' ? [content.compose, content.compose_opened] : [content.env, content.env_opened];
            put(part, { text: text ?? '', opened: { text: null, version: version ?? '' } }, { at: draft.at });
        };
        const open = async () => {
            try {
                const parts = (['compose', 'env'] as const).filter((part) => !ready.current.has(keys[part]));
                const drafts = await Promise.all(parts.map((part) => openDraft(service, keys[part])));
                if (!current) return;
                parts.forEach((part, i) => restore(part, drafts[i]));
                setOpening(false);
                setUnanswered(false);
            } catch {
                if (!current) return;
                setUnanswered(true);
                retry = setTimeout(() => void open(), AGAIN);
            }
        };
        dropOldDrafts();
        void open();
        return () => {
            current = false;
            clearTimeout(retry);
        };
    }, [service, keys.compose, keys.env, put]);

    useEffect(() => {
        const hide = [showDraft(keys.compose), showDraft(keys.env)];
        return () => hide.forEach((stop) => stop());
    }, [keys.compose, keys.env]);
    const trouble = useSyncExternalStore(
        onTrouble,
        () => troubleOf(keys.compose) ?? troubleOf(keys.env),
        () => null,
    );

    const edit = (part: Part) => (text: string, from: 'typing' | 'edit') => {
        const live = now.current.texts[part];
        // The editor also repeats what it was given.
        if (plainBreaks(text) === plainBreaks(live.text)) return;
        setErrors((errors) => ({ ...errors, [part]: undefined }));
        setLost(false);
        // Back at what it was opened with, it follows the hub again.
        put(part, takeOver({ ...live, text }, now.current.hub[part]), {
            shown: from === 'typing' ? text : live.text,
            typed: true,
        });
    };

    const save = () =>
        new Promise<boolean>((resolve) => {
            const { texts: sent, hub } = now.current;
            let accepted = false;
            router.put(`/services/${service}`, changesToSave(sent, hub), {
                preserveScroll: true,
                preserveState: true,
                onStart: () => {
                    setSaving(true);
                    setErrors({});
                },
                onSuccess: ({ component, props }) => {
                    // A hub that locked meanwhile answers with its locked page. The draft is still there.
                    if (component !== 'Services/Show') return;
                    const page = props as unknown as SavedTexts & { service: { compose: string } };
                    const result = both({ ...page, compose: page.service.compose });
                    now.current.hub = result;
                    const live = now.current.texts;
                    put('compose', afterSave(live.compose, sent.compose.text, result.compose, false));
                    put('env', afterSave(live.env, sent.env.text, result.env, true));
                    accepted = true;
                },
                onError: setErrors,
                onFinish: () => {
                    setSaving(false);
                    resolve(accepted);
                },
            });
        });

    const dirty = { compose: isEdited(texts.compose, hub.compose), env: isEdited(texts.env, hub.env) };
    const other = otherDraft(account, service, source);

    return {
        compose: texts.compose.text,
        env: texts.env.text,
        revisions,
        setCompose: edit('compose'),
        setEnv: edit('env'),
        dirty,
        /** When the draft was last typed into, or null without one. */
        draftAt: newest(dirty.compose ? at.compose : '', dirty.env ? at.env : ''),
        opening,
        /** The hub did not answer when it was asked to open the draft. It is asked again. */
        unanswered,
        /** Why what was typed is only in this tab's memory so far. */
        trouble,
        /** A draft of this service could not be opened any more. */
        lost,
        /** A Compose draft for another source than the one in use. */
        other,
        /** The hub's Compose file is no longer the one the draft began from. */
        conflict: !saving && dirty.compose && texts.compose.opened.version !== saved.compose_version,
        saving,
        errors,
        save,
        /** From now on the draft is an edit of the hub's newest file, so a save goes over it. */
        keepMine: () => put('compose', { text: now.current.texts.compose.text, opened: now.current.hub.compose }),
        discard: () => {
            setErrors({});
            put('compose', untouched(now.current.hub.compose));
            put('env', untouched(now.current.hub.env));
        },
        /** Puts the draft of another source into the editor. False when the hub can't open it now. */
        takeOther: async (from: string): Promise<boolean> => {
            const key = composeKey(account, service, from);
            try {
                const draft = await openDraft(service, key);
                if (draft === 'lost') setLost(true);
                else if (draft) edit('compose')(draft.content.compose ?? '', 'edit');
                dropDraft(key);
                looked((times) => times + 1);
                return true;
            } catch {
                return false;
            }
        },
        dropOther: (from: string) => {
            discardStored(composeKey(account, service, from));
            looked((times) => times + 1);
        },
    };
}

/** Of two ISO times, either of which may be missing. */
const newest = (one: string, other: string) => (one > other ? one : other) || null;

export type ServiceTexts = ReturnType<typeof useServiceTexts>;
