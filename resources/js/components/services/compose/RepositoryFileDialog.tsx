import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Field from '@/components/Field';
import { restoreQuestion } from '@/components/services/compose/RepositoryFiles';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Dialog from '@/components/ui/Dialog';
import Segmented from '@/components/ui/Segmented';
import Skeleton from '@/components/ui/Skeleton';
import { languageOf } from '@/lib/codeLanguage';
import { confirm } from '@/lib/confirm';
import { fileUrl, isFilePath } from '@/lib/gitSource';
import { getJson } from '@/lib/http';

interface OpenedFile {
    /** What the service uses. */
    content: string | null;
    repository: string | null;
    /** Stands for the repository's version, so the hub knows which one an edit was made from. */
    version: string | null;
    overridden: boolean;
    changed: boolean;
    error: string | null;
}

type Version = 'own' | 'repository';

const nothing: OpenedFile = {
    content: '',
    repository: null,
    version: null,
    overridden: false,
    changed: false,
    error: null,
};

/** One file of the repository, to be used in a version of the service's own. */
export default function RepositoryFileDialog({
    service,
    path,
    taken,
    onClose,
    onDone,
}: {
    service: string;
    /** Null for one the repository doesn't have. */
    path: string | null;
    /** Paths that can't be added, because there is a file already. */
    taken: string[];
    onClose: () => void;
    onDone: () => void;
}) {
    const [file, setFile] = useState<OpenedFile | null>(path === null ? nothing : null);
    const [text, setText] = useState('');
    // What the editor starts with whenever it is shown again.
    const [opened, setOpened] = useState('');
    const [version, setVersion] = useState<Version>('own');
    const [name, setName] = useState('');
    const [errors, setErrors] = useState<{ path?: string; content?: string }>({});
    const [sending, setSending] = useState(false);

    useEffect(() => {
        if (path === null) return;
        let current = true;
        void getJson<OpenedFile>(fileUrl(service, path))
            .catch((error: Error): OpenedFile => ({ ...nothing, content: null, error: `${error.message}.` }))
            .then((next) => {
                if (!current) return;
                setFile(next);
                setText(next.content ?? '');
                setOpened(next.content ?? '');
            });
        return () => {
            current = false;
        };
    }, [service, path]);

    const dirty = file !== null && (text !== (file.content ?? '') || name !== '');
    const target = path ?? name.trim();
    const during = {
        preserveScroll: true,
        onStart: () => setSending(true),
        onFinish: () => setSending(false),
        onSuccess: onDone,
    };

    const save = () => {
        if (!isFilePath(target)) {
            setErrors({ path: 'Type a path inside the repository, like web/nginx.conf.' });
        } else if (path === null && taken.includes(target)) {
            setErrors({ path: 'There is a file at this path already. Choose it in the list.' });
        } else {
            setErrors({});
            const opened = file?.version ?? undefined;
            router.put(fileUrl(service, target), { content: text, opened }, { ...during, onError: setErrors });
        }
    };
    const restore = async () => {
        const added = file?.repository === null;
        const action = added ? 'Delete the file' : "Use the repository's version";
        if (await confirm(restoreQuestion(target, added), { action })) router.delete(fileUrl(service, target), during);
    };
    const show = (next: Version) => {
        setOpened(text);
        setVersion(next);
    };

    return (
        <Dialog
            open
            wide
            dirty={dirty}
            onClose={onClose}
            title={path === null ? 'Add a file' : file?.overridden ? 'Edit your version' : 'Override a file'}
            description={
                path === null ? (
                    'A file the repository does not have, there for every build of this service.'
                ) : (
                    <span className="font-mono wrap-anywhere">{path}</span>
                )
            }
        >
            <form
                className="space-y-3"
                onSubmit={(event) => {
                    event.preventDefault();
                    save();
                }}
            >
                {path === null && (
                    <Field
                        label="Path in the repository"
                        placeholder="web/nginx.conf"
                        maxLength={300}
                        spellCheck={false}
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        error={errors.path}
                    />
                )}
                {file?.error && (
                    <p role="alert" className="text-sm text-danger">
                        {file.content === null
                            ? 'Could not open the file.'
                            : "Could not read the repository's version."}{' '}
                        {file.error}
                    </p>
                )}
                {file?.overridden && (
                    <div className="flex flex-wrap items-center gap-2">
                        {file.repository !== null && (
                            <Segmented
                                label="Version"
                                value={version}
                                onChange={show}
                                options={[
                                    { value: 'own', label: 'Your version' },
                                    { value: 'repository', label: "Repository's version" },
                                ]}
                            />
                        )}
                        <Badge tone="info">{file.repository === null && !file.error ? 'Added' : 'Overridden'}</Badge>
                        {file.changed && <Badge tone="warning">Changed in the repository</Badge>}
                    </div>
                )}
                {file?.changed && (
                    <p className="text-sm text-fg-muted">
                        {file.repository === null
                            ? 'The repository no longer has this file. Yours is still used.'
                            : "The repository's version is not the one you overrode. Take over what you need from it, then save yours."}
                    </p>
                )}
                {!file ? (
                    <Skeleton className="h-80" />
                ) : (
                    (file.content !== null || path === null) && (
                        <CodeEditor
                            key={version}
                            label={version === 'own' ? 'Your version' : "Repository's version"}
                            language={languageOf(target)}
                            rows={16}
                            sizeKey="repository-file"
                            readOnly={version === 'repository'}
                            defaultValue={version === 'own' ? opened : (file.repository ?? '')}
                            onChange={version === 'own' ? setText : undefined}
                        />
                    )
                )}
                {(errors.content || (path !== null && errors.path)) && (
                    <p role="alert" className="error whitespace-pre-line">
                        {errors.content ?? errors.path}
                    </p>
                )}
                <div className="flex flex-wrap justify-end gap-2 pt-1">
                    {file?.overridden && (
                        <Button
                            type="button"
                            variant="ghost"
                            className="sm:mr-auto"
                            disabled={sending}
                            onClick={() => void restore()}
                        >
                            {file.repository === null && !file.error
                                ? 'Delete the file'
                                : "Use the repository's version"}
                        </Button>
                    )}
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={sending || !file || file.content === null}>
                        {sending
                            ? 'Saving…'
                            : path === null
                              ? 'Add file'
                              : file?.overridden
                                ? 'Save your version'
                                : 'Override file'}
                    </Button>
                </div>
            </form>
        </Dialog>
    );
}
