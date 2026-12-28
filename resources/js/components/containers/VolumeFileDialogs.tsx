import { useForm } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import { confirm } from '@/lib/confirm';
import { humanSize } from '@/lib/history';
import { inOneLine, joined } from '@/lib/volumeFiles';

/** What the hub takes in one go; `MOST_UPLOADED` and the server's own limit on files. */
const MOST_BYTES = 500 * 1024 * 1024;
const MOST_FILES = 20;

const during = { preserveScroll: true, preserveState: true, only: ['listing'] };

/** Names a new folder or an empty file, or gives something another name. */
export function FileNameDialog({
    action,
    folder,
    kind,
    current,
    onCreated,
    onClose,
}: {
    /** Where the volume's files are. */
    action: string;
    folder: string;
    kind: 'folder' | 'file';
    /** The name it has now, when it is there already. */
    current?: string;
    /** Told the name of what was just made. */
    onCreated: (name: string) => void;
    onClose: () => void;
}) {
    const form = useForm({ file_name: current ?? '' });
    const verb = current === undefined ? 'Create' : 'Rename';
    const send = () => {
        const options = { ...during, onSuccess: onClose };
        if (current === undefined) {
            form.transform(({ file_name }) => ({ kind, path: folder, file_name }));
            form.post(action, {
                ...options,
                onSuccess: (page) => {
                    onClose();
                    // Full access ran out, so the hub made nothing.
                    if (page.component === 'Locked') return;
                    onCreated(form.data.file_name.trim());
                },
            });
        } else {
            form.transform(({ file_name }) => ({ path: joined(folder, current), file_name }));
            form.put(action, options);
        }
    };

    return (
        <Dialog
            open
            onClose={onClose}
            title={
                current === undefined ? `Create ${kind === 'folder' ? 'a folder' : 'an empty file'}` : `Rename ${kind}`
            }
            description={
                <span className="font-mono wrap-anywhere">
                    {current === undefined ? folder || 'At the top of the volume' : inOneLine(joined(folder, current))}
                </span>
            }
        >
            <form
                className="space-y-4"
                noValidate
                onSubmit={(event) => {
                    event.preventDefault();
                    send();
                }}
            >
                <Field
                    label={current === undefined ? 'Name' : 'New name'}
                    name="file_name"
                    required
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    className="input font-mono"
                    placeholder={kind === 'folder' ? 'uploads' : 'app.ini'}
                    value={form.data.file_name}
                    onChange={(event) => form.setData('file_name', event.target.value)}
                    error={form.errors.file_name}
                />
                <div className="flex justify-end gap-2">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={form.processing}>
                        {form.processing ? `${verb.slice(0, -1)}ing…` : current === undefined ? `Create ${kind}` : verb}
                    </Button>
                </div>
            </form>
        </Dialog>
    );
}

/** Copies files of the reader's computer into a folder of the volume. */
export function UploadDialog({
    action,
    folder,
    place,
    taken,
    onClose,
}: {
    action: string;
    folder: string;
    /** The folder's name, or the volume's. */
    place: string;
    /** Names that are in the folder already. */
    taken: Set<string>;
    onClose: () => void;
}) {
    const form = useForm<{ kind: string; path: string; replace: boolean; files: File[] }>({
        kind: 'upload',
        path: folder,
        replace: false,
        files: [],
    });
    const [refusal, setRefusal] = useState<string | null>(null);
    const [over, setOver] = useState(false);
    const { files } = form.data;
    const replaced = files.filter((file) => taken.has(file.name));
    const error = refusal ?? (form.errors as Record<string, string | undefined>).files;

    const choose = (chosen: FileList | null) => {
        if (!chosen?.length) return;
        // The same name twice is the same place, so the later one counts.
        const byName = new Map([...files, ...chosen].map((file) => [file.name, file]));
        form.setData('files', [...byName.values()]);
        form.clearErrors();
        setRefusal(null);
    };
    const leave = () => {
        form.cancel();
        onClose();
    };
    const send = async () => {
        const size = files.reduce((sum, file) => sum + file.size, 0);
        if (files.length === 0) return setRefusal('Choose a file.');
        if (files.length > MOST_FILES) return setRefusal(`Choose at most ${MOST_FILES} files at a time.`);
        if (size > MOST_BYTES) {
            return setRefusal(`They are ${humanSize(size)} together. The hub takes 500 MB at a time.`);
        }
        const names = replaced.length === 1 ? replaced[0].name : `${replaced.length} files`;
        const question = `Replace ${names}? What is in ${replaced.length === 1 ? 'it' : 'them'} now is lost.`;
        if (replaced.length > 0 && !(await confirm(question, { action: 'Replace' }))) return;

        form.transform((data) => ({ ...data, replace: replaced.length > 0 ? 1 : 0 }));
        form.post(action, { ...during, forceFormData: true, onSuccess: onClose });
    };
    const sent = form.progress?.percentage ?? 0;

    return (
        <Dialog
            open
            onClose={leave}
            dirty={files.length > 0}
            title="Upload files"
            description={
                <>
                    Into <span className="font-mono wrap-anywhere">{inOneLine(place)}</span>. At most 500 MB at a time.
                </>
            }
        >
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    void send();
                }}
            >
                <label
                    data-over={over || undefined}
                    className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-lg border border-dashed border-line-strong px-4 py-4 text-center text-sm focus-within:ring-2 focus-within:ring-focus hover:bg-hover data-over:border-accent-ink data-over:bg-hover"
                    onDragOver={(event) => {
                        event.preventDefault();
                        setOver(true);
                    }}
                    onDragLeave={() => setOver(false)}
                    onDrop={(event) => {
                        event.preventDefault();
                        setOver(false);
                        if (!form.processing) choose(event.dataTransfer.files);
                    }}
                >
                    <Icon name="upload" size={20} className="text-fg-subtle" />
                    <span className="font-medium">{files.length > 0 ? 'Choose more files' : 'Choose files'}</span>
                    <span className="text-xs text-fg-muted pointer-coarse:hidden">or drop them here</span>
                    <input
                        type="file"
                        multiple
                        className="sr-only"
                        disabled={form.processing}
                        onChange={(event) => {
                            choose(event.target.files);
                            // So the same file can be chosen again after it was taken off the list.
                            event.target.value = '';
                        }}
                    />
                </label>
                {files.length > 0 && (
                    <ul aria-label="Chosen files" className="max-h-60 divide-y divide-line overflow-y-auto text-sm">
                        {files.map((file) => (
                            <li key={file.name} className="flex items-center gap-3 py-1.5">
                                <span className="min-w-0 flex-1">
                                    <span className="font-mono text-xs/5 wrap-anywhere">{file.name}</span>
                                    {taken.has(file.name) && (
                                        <span className="block text-xs text-warning">Replaces the one there</span>
                                    )}
                                </span>
                                <span className="shrink-0 text-xs text-fg-muted tabular-nums">
                                    {humanSize(file.size)}
                                </span>
                                <button
                                    type="button"
                                    aria-label={`Take ${file.name} off the list`}
                                    disabled={form.processing}
                                    className="tap shrink-0 justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg disabled:opacity-50"
                                    onClick={() =>
                                        form.setData(
                                            'files',
                                            files.filter((other) => other !== file),
                                        )
                                    }
                                >
                                    <Icon name="close" />
                                </button>
                            </li>
                        ))}
                    </ul>
                )}
                {error && (
                    <p role="alert" className="error whitespace-pre-line">
                        {error}
                    </p>
                )}
                <div className="flex flex-wrap items-center justify-end gap-2">
                    {form.processing && (
                        <p role="status" className="mr-auto text-sm text-fg-muted tabular-nums">
                            {sent < 100 ? `${Math.floor(sent)}% sent to the hub` : 'Copying into the volume'}
                        </p>
                    )}
                    <Button type="button" variant="ghost" onClick={leave}>
                        Cancel
                    </Button>
                    <Button disabled={form.processing}>{form.processing ? 'Uploading…' : 'Upload files'}</Button>
                </div>
            </form>
        </Dialog>
    );
}
