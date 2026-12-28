import { useRef, useState } from 'react';
import type { ReactNode } from 'react';

import type { ServiceTexts } from '@/components/services/useServiceTexts';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import { confirm } from '@/lib/confirm';
import { namesOf } from '@/lib/textDraft';
import { timeAgo, useNow } from '@/lib/time';
import { cn } from '@/lib/utils';

/**
 * How the two texts stand, with the tab's one Save. It keeps its place, so nothing moves with the first
 * letter typed, and stays in view only while there is something to save.
 */
export default function DraftNotice({
    texts,
    savedCompose,
    undeployed,
}: {
    texts: ServiceTexts;
    savedCompose: string;
    /** What is saved isn't what runs. */
    undeployed: boolean;
}) {
    const { dirty, draftAt, opening, unanswered, lost, trouble, conflict, saving, errors, other } = texts;
    const [comparing, setComparing] = useState(false);
    const [asking, setAsking] = useState(false);
    const [unread, setUnread] = useState(false);
    const edited = dirty.compose || dirty.env;
    const refused = (errors.compose && !conflict) || errors.env;

    const save = useRef<HTMLButtonElement>(null);
    const discard = async () => {
        const what = !dirty.env ? 'the Compose file' : !dirty.compose ? 'the environment' : 'both texts';
        if (await confirm(`Discard the draft? What you changed in ${what} is lost.`, { action: 'Discard draft' })) {
            texts.discard();
            // The button that had the focus is gone; Save stands where it was.
            requestAnimationFrame(() => save.current?.focus());
        }
    };
    const saveMine = () => {
        texts.keepMine();
        void texts.save();
    };
    const from = other && namesOf(other.source);
    const takeOther = async (source: string) => {
        const question = 'Replace the text in the editor? It holds a draft, and there is one for each file.';
        if (dirty.compose && !(await confirm(question, { action: 'Replace' }))) return;
        setAsking(true);
        setUnread(!(await texts.takeOther(source)));
        setAsking(false);
    };

    let state: ReactNode = undeployed ? 'Saved, not deployed yet' : 'No unsaved changes';
    if (opening) {
        state = unanswered ? 'The hub did not answer. Your draft opens as soon as it does.' : 'Opening your draft…';
    } else if (edited) {
        state = (
            <>
                Draft from <Typed at={draftAt} />, not saved
            </>
        );
    } else if (lost) state = "This draft can't be opened any more.";

    return (
        <section
            aria-label="Draft"
            data-draft-bar
            className={cn(
                'space-y-3 rounded-2xl border bg-popover px-4 py-3 text-sm backdrop-blur-lg',
                // With large text it would cover what is being edited. Clear of a message, which sticks to the same place.
                edited &&
                    'z-4 min-[22rem]:sticky min-[22rem]:top-16 min-[22rem]:bottom-4 [html:has([data-flash])_&]:top-28',
                edited ? 'border-line-strong shadow-overlay' : 'border-line shadow-raised',
            )}
        >
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
                <div
                    className={cn('flex min-w-0 flex-1 basis-36 items-start gap-2 sm:basis-56', conflict && 'basis-56')}
                >
                    <Icon
                        name={edited ? 'rename' : lost ? 'info' : 'done'}
                        className={cn('mt-0.5 max-sm:hidden', edited ? 'text-accent-ink' : 'text-fg-muted')}
                    />
                    <div className="min-w-0">
                        <p role="status">{state}</p>
                        {refused && (
                            <p role="alert" className="text-danger">
                                Could not save. The reason is under{' '}
                                {errors.compose ? 'the Compose file' : 'the environment'}.
                            </p>
                        )}
                        {edited && trouble && (
                            <p role="alert" className="text-warning">
                                {trouble === 'elsewhere'
                                    ? 'This browser already keeps another draft of it, from another tab. Save this one, or it goes with this page.'
                                    : 'This browser could not keep it yet, because the hub is locked or did not answer. Leave this page open.'}
                            </p>
                        )}
                        {conflict && (
                            <p role="alert" className="text-warning">
                                The saved Compose file changed since this draft began.
                            </p>
                        )}
                    </div>
                </div>
                <div
                    className={cn('ml-auto flex flex-wrap items-center justify-end gap-2', conflict && 'max-sm:w-full')}
                >
                    {conflict && (
                        <Button type="button" variant="ghost" onClick={() => setComparing(true)}>
                            Show the saved file
                        </Button>
                    )}
                    {edited && (
                        <Button type="button" variant="ghost" disabled={saving} onClick={() => void discard()}>
                            <span>
                                Discard<span className="max-sm:sr-only"> draft</span>
                            </span>
                        </Button>
                    )}
                    <Button
                        ref={save}
                        type="button"
                        disabled={saving || !edited || opening}
                        onClick={conflict ? saveMine : () => void texts.save()}
                    >
                        {saving ? 'Saving…' : conflict ? 'Save mine' : 'Save'}
                    </Button>
                </div>
            </div>
            {other && from && !opening && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line pt-3">
                    <p className="min-w-0 flex-1 basis-56 text-fg-muted">
                        There is also a draft of{' '}
                        {from.path ? (
                            <>
                                <span className="font-mono wrap-anywhere">{from.path}</span>
                                {from.repository && (
                                    <>
                                        {' '}
                                        in <span className="font-mono wrap-anywhere">{from.repository}</span> on{' '}
                                        <span className="font-mono wrap-anywhere">{from.branch}</span>
                                    </>
                                )}
                            </>
                        ) : (
                            'the hand-written file'
                        )}
                        , from <Typed at={other.at} />.{unread && ' The hub did not answer. Try again.'}
                    </p>
                    <div className="flex flex-wrap gap-2 max-sm:w-full max-sm:justify-end">
                        <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            disabled={asking}
                            onClick={() => void takeOther(other.source)}
                        >
                            Put it into the editor
                        </Button>
                        <Button type="button" variant="ghost" size="sm" onClick={() => texts.dropOther(other.source)}>
                            Discard it
                        </Button>
                    </div>
                </div>
            )}
            <Dialog
                open={comparing}
                wide
                onClose={() => setComparing(false)}
                title="Saved Compose file"
                description="What the hub has now. Take over what you need from it, then save yours."
            >
                <CodeEditor
                    label="Saved Compose file"
                    language="yaml"
                    rows={18}
                    sizeKey="saved-compose"
                    readOnly
                    defaultValue={savedCompose}
                />
                <div className="flex justify-end">
                    <Button type="button" variant="ghost" onClick={() => setComparing(false)}>
                        Close
                    </Button>
                </div>
            </Dialog>
        </section>
    );
}

/** "Draft from now" would read as its beginning. */
function Typed({ at }: { at: string | null }) {
    useNow();

    return at && timeAgo(at) === 'now' ? 'just now' : <Time value={at} />;
}
