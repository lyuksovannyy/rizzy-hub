import { router, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import type { EditorHandle } from '@/components/ui/CodeEditor';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Skeleton from '@/components/ui/Skeleton';
import { languageOf } from '@/lib/codeLanguage';
import { confirm } from '@/lib/confirm';
import { getJson } from '@/lib/http';
import { download, forgetUnsaved, keepUnsaved, signedIn, unsavedText } from '@/lib/unsavedText';
import { contentUrl, downloadUrl, inOneLine, mixesLineBreaks, placeOf, withMark } from '@/lib/volumeFiles';
import type { SharedProps } from '@/types';

const CHANGED = 'The file was changed since you opened it.';

router.on('navigate', ({ detail: { page } }) => {
    const { auth } = page.props as Partial<SharedProps>;
    if (auth !== undefined) signedIn(auth?.id ?? null);
});

interface OpenedFile {
    content: string | null;
    /** Of the file as it was read; the hub saves only over that one. */
    checksum: string | null;
    error: string | null;
}

/**
 * One text file of a volume. What is in it is asked for here and never stored by the browser. What was
 * typed and not saved is there again when the file is opened the next time.
 */
export default function VolumeFileEditor({
    base,
    path,
    description,
    busy,
    children,
}: {
    /** Where the volume's pages are. */
    base: string;
    path: string;
    description: ReactNode;
    /** Why it can't be saved right now. */
    busy: string | null;
    /** What to know before changing it. */
    children?: ReactNode;
}) {
    const [file, setFile] = useState<OpenedFile | null>(null);
    // What the editor starts with. A save changes `file` and leaves this, or the cursor would jump.
    const [start, setStart] = useState({ text: '', times: 0 });
    const [text, setText] = useState('');
    const [errors, setErrors] = useState<{ content?: string; checksum?: string }>({});
    const [saving, setSaving] = useState(false);
    const [isBack, setIsBack] = useState(false);
    const { auth } = usePage<SharedProps>().props;
    const account = auth?.id ?? null;
    const field = useRef<HTMLDivElement>(null);
    const editor = useRef<EditorHandle>(null);
    const { name } = placeOf(path);

    const read = useCallback(
        () =>
            getJson<OpenedFile>(contentUrl(base, path)).catch((error: Error): OpenedFile => ({
                content: null,
                checksum: null,
                error: `${error.message}.`,
            })),
        [base, path],
    );
    const open = useCallback(async () => {
        const next = await read();
        const typed = unsavedText(base, path);
        const text = typed?.text ?? next.content ?? '';
        setFile(typed ? { ...typed, error: null } : next);
        setText(text);
        setIsBack(!!typed);
        if (typed && next.error) setErrors({ content: next.error });
        else setErrors(typed && next.checksum !== typed.checksum ? { checksum: CHANGED } : {});
        setStart(({ times }) => ({ text, times: times + 1 }));
    }, [read, base, path]);
    useEffect(() => void open(), [open]);

    const content = file?.content ?? null;
    const dirty = content !== null && text !== content;
    const checksum = file?.checksum ?? null;
    useEffect(() => {
        if (content === null) return;
        if (dirty) keepUnsaved(account, { base, path, text, content, checksum });
        else forgetUnsaved(base, path);
    }, [account, base, path, text, content, checksum, dirty]);
    useLeaveQuestion(dirty, name, () => forgetUnsaved(base, path));

    const save = (expected = checksum) => {
        if (content === null || saving || busy) return;
        // Asked for, not `text`: Ctrl+S right after a key is faster than the next render.
        const sent = withMark(content, editor.current?.text() ?? text);
        router.put(
            `${base}/files/content`,
            { path, content: sent, checksum: expected ?? 'unknown' },
            {
                preserveScroll: true,
                preserveState: true,
                only: ['listing'],
                onStart: () => setSaving(true),
                onFinish: () => setSaving(false),
                onError: setErrors,
                onSuccess: async (page) => {
                    // Refused: what was typed waits for the unlock.
                    if (page.component === 'Locked') return;
                    setErrors({});
                    setIsBack(false);
                    const saved = await read();
                    // The text that was sent counts as opened, whatever was typed since.
                    // If somebody changed the file since, the next save must meet that change.
                    setFile(saved.content === sent ? saved : { content: sent, checksum: 'changed', error: null });
                },
            },
        );
    };
    const saveOver = async () => {
        if (!(await confirm(`Replace ${name}? The change somebody else made is lost.`, { action: 'Replace' }))) return;
        const { checksum, error } = await read();
        if (error) setErrors({ content: `Not saved. ${error}` });
        else save(checksum);
    };
    const openSaved = async () => {
        if (await confirm('Discard what you typed? The editor opens the file as it is now.', { action: 'Discard' })) {
            forgetUnsaved(base, path);
            await open();
            field.current?.focus();
        }
    };

    return (
        <>
            <PageHeader
                icon="file"
                title={inOneLine(name)}
                description={description}
                actions={
                    <>
                        <Button
                            type="button"
                            variant="ghost"
                            icon="download"
                            onClick={() => download(downloadUrl(base, path))}
                        >
                            Download
                        </Button>
                        <Button
                            type="button"
                            reason={busy}
                            disabled={saving || content === null}
                            onClick={() => save()}
                        >
                            {saving ? 'Saving…' : 'Save'}
                        </Button>
                    </>
                }
            />
            {busy && <Reason>{busy}</Reason>}
            {children}
            {(errors.content ?? errors.checksum) && (
                <div className="flex flex-wrap items-center gap-2">
                    <p role="alert" className="error mt-0 min-w-0 flex-1 basis-64 whitespace-pre-line">
                        {errors.content ?? errors.checksum}
                    </p>
                    {errors.checksum && (
                        <>
                            <Button type="button" variant="ghost" size="sm" onClick={() => void openSaved()}>
                                Open the new one
                            </Button>
                            <Button type="button" variant="ghost" size="sm" onClick={() => void saveOver()}>
                                Save mine over it
                            </Button>
                        </>
                    )}
                </div>
            )}
            {!file ? (
                <Skeleton className="h-96" />
            ) : content === null ? (
                <EmptyState icon="file" title="It can't be edited here">
                    {file.error}
                </EmptyState>
            ) : (
                <div
                    ref={field}
                    tabIndex={-1}
                    className="space-y-2 outline-none"
                    onKeyDown={(event) => {
                        if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === 's') {
                            event.preventDefault();
                            save();
                        }
                    }}
                >
                    <CodeEditor
                        key={start.times}
                        label={`Text of ${name}`}
                        language={languageOf(name)}
                        rows={24}
                        sizeKey="volume-file"
                        defaultValue={start.text}
                        onChange={setText}
                        handle={editor}
                    />
                    {dirty && isBack && !errors.checksum && (
                        <div className="flex flex-wrap items-center gap-2">
                            <p className="text-sm text-warning">This is what you typed before.</p>
                            <Button type="button" variant="ghost" size="sm" onClick={() => void openSaved()}>
                                Discard it
                            </Button>
                        </div>
                    )}
                    <p role="status" className="text-xs text-fg-muted empty:hidden">
                        {dirty && 'Not saved yet. Download gives the file as it was last saved. '}
                        {mixesLineBreaks(content) &&
                            'Its lines end in two ways, Windows and Unix. Saving makes them all the same.'}
                    </p>
                </div>
            )}
        </>
    );
}

/**
 * Asks before a link leaves a text behind that is not saved. Back and a lock can't be held up; what was
 * typed is kept for them.
 */
function useLeaveQuestion(dirty: boolean, name: string, discard: () => void) {
    const agreed = useRef(false);
    const onLeave = useRef(discard);
    useEffect(() => {
        onLeave.current = discard;
    });

    useEffect(() => {
        if (!dirty) return;

        return router.on('before', (event) => {
            const { visit } = event.detail;
            const here = window.location.pathname + window.location.search;
            const leaves = visit.method === 'get' && !visit.prefetch && visit.url.pathname + visit.url.search !== here;
            if (!leaves || agreed.current) return;
            event.preventDefault();
            void confirm(`Leave ${name}? What you typed is not saved.`, { action: 'Leave' }).then((leave) => {
                if (!leave) return;
                agreed.current = true;
                onLeave.current();
                router.visit(visit.url.href);
            });
        });
    }, [dirty, name]);
}
