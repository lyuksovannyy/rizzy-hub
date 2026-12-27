import { router } from '@inertiajs/react';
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
import { contentUrl, downloadUrl, inOneLine, mixesLineBreaks, placeOf, withMark } from '@/lib/volumeFiles';

interface OpenedFile {
    content: string | null;
    /** Of the file as it was read; the hub saves only over that one. */
    checksum: string | null;
    error: string | null;
}

/** One text file of a volume. What is in it is asked for here and never stored by the browser. */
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
        setFile(next);
        setText(next.content ?? '');
        setErrors({});
        setStart(({ times }) => ({ text: next.content ?? '', times: times + 1 }));
    }, [read]);
    useEffect(() => void open(), [open]);

    const content = file?.content ?? null;
    const dirty = content !== null && text !== content;
    useLeaveQuestion(dirty, name);

    const save = (checksum = file?.checksum) => {
        if (content === null || saving || busy) return;
        // Asked for, not `text`: Ctrl+S right after a key is faster than the next render.
        const sent = withMark(content, editor.current?.text() ?? text);
        router.put(
            `${base}/files/content`,
            { path, content: sent, checksum: checksum ?? 'unknown' },
            {
                preserveScroll: true,
                preserveState: true,
                only: ['listing'],
                onStart: () => setSaving(true),
                onFinish: () => setSaving(false),
                onError: setErrors,
                onSuccess: async () => {
                    setErrors({});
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
            await open();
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
                            onClick={() => window.location.assign(downloadUrl(base, path))}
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
                    className="space-y-2"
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
                    <p role="status" className="text-xs text-fg-muted empty:hidden">
                        {dirty && 'Not saved yet. '}
                        {mixesLineBreaks(content) &&
                            'Its lines end in two ways, Windows and Unix. Saving makes them all the same.'}
                    </p>
                </div>
            )}
        </>
    );
}

/** Asks before a text that is not saved is left behind. */
function useLeaveQuestion(dirty: boolean, name: string) {
    const agreed = useRef(false);

    useEffect(() => {
        if (!dirty) return;
        const unload = (event: BeforeUnloadEvent) => event.preventDefault();
        window.addEventListener('beforeunload', unload);
        const stop = router.on('before', (event) => {
            const { visit } = event.detail;
            const here = window.location.pathname + window.location.search;
            const leaves = visit.method === 'get' && !visit.prefetch && visit.url.pathname + visit.url.search !== here;
            if (!leaves || agreed.current) return;
            event.preventDefault();
            void confirm(`Leave ${name}? What you typed is not saved.`, { action: 'Leave' }).then((leave) => {
                if (!leave) return;
                agreed.current = true;
                router.visit(visit.url.href);
            });
        });

        return () => {
            window.removeEventListener('beforeunload', unload);
            stop();
        };
    }, [dirty, name]);
}
