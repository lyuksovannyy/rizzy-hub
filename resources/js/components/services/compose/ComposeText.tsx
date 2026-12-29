import { router } from '@inertiajs/react';
import { useEffect, useMemo, useRef, useState } from 'react';

import { withVariables } from '@/components/services/compose/EnvironmentText';
import LiveEditor from '@/components/services/compose/LiveEditor';
import { restoreQuestion } from '@/components/services/compose/RepositoryFiles';
import PortFindings, { marksOf } from '@/components/services/compose/PortFindings';
import { useSteadyPlace } from '@/components/services/compose/useSteadyPlace';
import type { ComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import Button from '@/components/ui/Button';
import type { EditorHandle } from '@/components/ui/CodeEditor';
import Menu, { MenuChoice, MenuHeading } from '@/components/ui/Menu';
import Icon from '@/components/ui/Icon';
import SectionHeader from '@/components/ui/SectionHeader';
import Skeleton from '@/components/ui/Skeleton';
import { confirm } from '@/lib/confirm';
import { askable, fileUrl } from '@/lib/gitSource';
import { getJson } from '@/lib/http';
import type { GitSource } from '@/types';
import type { PortFinding } from '@/types/ports';

const EXAMPLE = 'services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports:\n      - "8080:80"';

const lineOf = ({ line }: PortFinding) => line;

/** The hub says so of each variable the file reads and nothing sets. */
const UNSET = /^(\w+) is not set; using an empty string$/;

/** Those variables apart from what else the hub warns of. */
export function unsetIn(warnings: string[]): { unset: string[]; others: string[] } {
    const unset = warnings.flatMap((warning) => UNSET.exec(warning)?.[1] ?? []);

    return { unset: [...new Set(unset)], others: warnings.filter((warning) => !UNSET.test(warning)) };
}

/** The whole Compose file as text: the only place its content is held. */
export default function ComposeText({
    service,
    deployed,
    git,
    texts,
    read,
    variables,
    onOpenEnvironment,
}: {
    service: string;
    deployed: boolean;
    git: GitSource | null;
    texts: ServiceTexts;
    read: ComposeBlocks;
    /** Names the project's shared databases give to every file. */
    variables: string[];
    /** Shows the environment, where variables were added to be filled in. */
    onOpenEnvironment: () => void;
}) {
    const { compose, revisions, setCompose, errors, conflict, opening } = texts;
    const refusal = conflict ? undefined : errors.compose;
    const error = useRef<HTMLParagraphElement>(null);
    useEffect(() => {
        if (refusal) error.current?.scrollIntoView({ block: 'center' });
    }, [refusal]);

    // Each service that is typed gets a card above.
    const section = useRef<HTMLElement>(null);
    useSteadyPlace(section);

    const editor = useRef<EditorHandle>(null);
    const marks = useMemo(() => marksOf(read.ports, lineOf), [read.ports]);
    const { unset, others } = unsetIn(read.warnings);
    const addUnset = () => {
        texts.setEnv(withVariables(texts.env, unset), 'edit');
        onOpenEnvironment();
        requestAnimationFrame(() =>
            document.getElementById('service-environment')?.scrollIntoView({ block: 'center' }),
        );
    };
    const own = git?.overrides.some(({ path }) => path === git.compose_path);
    const restore = async (path: string) => {
        if (await confirm(restoreQuestion(path, false), { action: "Use the repository's version" })) {
            router.delete(fileUrl(service, path), { preserveScroll: true });
        }
    };

    return (
        <section ref={section} data-steady className="card space-y-3">
            <SectionHeader
                title="Compose file"
                description={
                    git &&
                    (own
                        ? 'Your version, used in every deploy instead of the one in the repository.'
                        : "The repository's file. An edit is saved as your own version; the repository stays as it is.")
                }
                actions={
                    git && (
                        <>
                            {own && (
                                <Button type="button" variant="ghost" onClick={() => void restore(git.compose_path)}>
                                    Use the repository&apos;s version
                                </Button>
                            )}
                            <FileMenu service={service} deployed={deployed} git={git} edited={texts.dirty.compose} />
                        </>
                    )
                }
            />
            {opening ? (
                <Skeleton className="h-80" />
            ) : (
                // Below the text: a file is wrong half of the time while it is typed, and nothing may move then.
                <div>
                    <LiveEditor
                        text={compose}
                        revision={revisions.compose}
                        onChange={(text) => setCompose(text, 'typing')}
                        label="Compose file"
                        language="yaml"
                        rows={18}
                        sizeKey="compose"
                        placeholder={EXAMPLE}
                        editor={editor}
                        marks={marks}
                    />
                    <PortFindings
                        findings={read.ports}
                        lineOf={lineOf}
                        onLine={(line) => editor.current?.reveal(line)}
                    />
                </div>
            )}
            {refusal ? (
                <p ref={error} role="alert" className="error whitespace-pre-line">
                    {refusal}
                </p>
            ) : (
                read.error && (
                    <p role="status" className="text-sm whitespace-pre-line text-danger">
                        {read.error}
                    </p>
                )
            )}
            {unset.length > 0 && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                    <p className="min-w-0 flex-1 basis-56 text-sm text-warning">
                        Not set, so empty: <span className="font-mono text-xs wrap-anywhere">{unset.join(', ')}</span>
                    </p>
                    <Button type="button" variant="ghost" size="sm" disabled={opening} onClick={addUnset}>
                        Add to the environment
                    </Button>
                </div>
            )}
            {others.map((warning) => (
                <p key={warning} className="text-sm text-warning">
                    {warning}
                </p>
            ))}
            {variables.length > 0 && (
                <p className="text-xs text-fg-muted">
                    From the project&apos;s shared databases:{' '}
                    {variables.map((name) => (
                        <code key={name} className="mr-1 inline-block wrap-anywhere">
                            {`\${${name}}`}
                        </code>
                    ))}
                </p>
            )}
        </section>
    );
}

/** Which of the repository's Compose files the service runs. Another one is used from the next deploy on. */
function FileMenu({
    service,
    deployed,
    git,
    edited,
}: {
    service: string;
    deployed: boolean;
    git: GitSource;
    /** Whether the editor holds a draft of the file in use. */
    edited: boolean;
}) {
    const [sending, setSending] = useState(false);
    const asked = askable({
        provider: git.url ? '' : (git.provider?.uuid ?? ''),
        repository: git.repository ?? '',
        url: git.url ?? '',
    });
    if (asked === null) return null;

    const use = async (path: string) => {
        if (path === git.compose_path) return;
        const question = `Use ${path}? ${deployed ? 'The next deploy runs it' : 'The service runs it'} instead of ${git.compose_path}.${edited ? ' Your draft stays in this browser.' : ''}`;
        if (!(await confirm(question, { action: 'Use this file', danger: false }))) return;
        router.put(
            `/services/${service}/git-source`,
            {
                ...(git.url ? { git_url: git.url } : { git_provider: git.provider?.uuid, repository: git.repository }),
                branch: git.branch,
                compose_path: path,
            },
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setSending(true),
                onFinish: () => setSending(false),
            },
        );
    };

    return (
        <Menu
            label={`Compose file: ${git.compose_path}. Choose another one`}
            trigger={
                <span className="flex min-w-0 items-center gap-2">
                    <span className="min-w-0 truncate font-mono text-xs" title={git.compose_path}>
                        {sending ? 'Reading it…' : git.compose_path}
                    </span>
                    <Icon name="chevron" size={14} />
                </span>
            }
            className="max-w-full"
        >
            {(close) => (
                <Files
                    asked={`${asked}&branch=${encodeURIComponent(git.branch)}`}
                    current={git.compose_path}
                    onPick={(path) => {
                        close();
                        void use(path);
                    }}
                />
            )}
        </Menu>
    );
}

interface Listing {
    compose_files: string[];
    error: string | null;
}

function Files({ asked, current, onPick }: { asked: string; current: string; onPick: (path: string) => void }) {
    const [listing, setListing] = useState<Listing | null>(null);
    useEffect(() => {
        let open = true;
        getJson<Listing>(`/git-files?${asked}`)
            .catch((error: Error): Listing => ({ compose_files: [], error: `${error.message}.` }))
            .then((answer) => open && setListing(answer))
            .catch(() => undefined);
        return () => {
            open = false;
        };
    }, [asked]);

    if (!listing) return <MenuHeading>Reading the repository…</MenuHeading>;
    const files = [...new Set([current, ...listing.compose_files])];

    return (
        <>
            <MenuChoice
                label="Compose files"
                value={current}
                options={files.map((path) => ({ value: path, label: path }))}
                onChange={onPick}
            />
            {listing.error && (
                <p role="alert" className="max-w-72 px-2.5 py-1.5 text-xs text-warning">
                    Could not list the others. {listing.error}
                </p>
            )}
        </>
    );
}
