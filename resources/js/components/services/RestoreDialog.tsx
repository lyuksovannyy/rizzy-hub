import type { FormComponentRef } from '@inertiajs/core';
import { Form } from '@inertiajs/react';
import { useEffect, useId, useRef, useState } from 'react';

import ComparisonNotice from '@/components/services/ComparisonNotice';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import type { SelectOption } from '@/components/ui/SelectField';
import Time from '@/components/ui/Time';
import WaitButton from '@/components/ui/WaitButton';
import { sendJson } from '@/lib/http';
import { useLast, useOpenings } from '@/lib/last';
import type { ProjectService } from '@/types';
import type { Comparison } from '@/types/backups';
import type { BackupRow } from '@/types/history';

/** What the hub answers: how the two differ, or why nothing can be restored. */
type Answer = Comparison | { error: string };

/** What the dialog has to know of a backup. */
export type RestoredBackup = Pick<BackupRow, 'uuid' | 'created_at' | 'from' | 'belongs'>;

/** Whether nothing is known to differ: the hub only never noted what this one belongs to. */
export const isOnlyUntold = (backup: RestoredBackup, comparison: Comparison) =>
    comparison.level === 'slight' && comparison.differences.length === 1 && !backup.belongs?.compose;

/** Replaces the data of a service with a backup's, once the reader knows how well the two fit. */
export default function RestoreDialog({
    service,
    backup,
    places,
    start,
    reason,
    hasDraft,
    onClose,
}: {
    service: ProjectService;
    /** The one to restore; null closes the dialog. */
    backup: RestoredBackup | null;
    /** The machines it can go to, and the one offered first. */
    places: SelectOption[];
    start: string | undefined;
    /** Why nothing can be restored right now. */
    reason: string | null;
    hasDraft: boolean;
    onClose: () => void;
}) {
    const chosen = useLast(backup);
    const openings = useOpenings(backup !== null);
    const [answer, setAnswer] = useState<Answer | null>(null);
    const doesNotFit = answer !== null && 'level' in answer && answer.level === 'major';

    return (
        <Dialog
            open={backup !== null}
            onClose={onClose}
            title={doesNotFit ? "This backup doesn't fit this service" : 'Restore a backup'}
            description={
                chosen && (
                    <>
                        {service.name}, {chosen.from ? 'uploaded' : 'made'}{' '}
                        <Time value={chosen.created_at} form="full" />
                    </>
                )
            }
        >
            {chosen && (
                <RestoreForm
                    key={openings}
                    service={service}
                    backup={chosen}
                    places={places}
                    start={start}
                    reason={reason}
                    hasDraft={hasDraft}
                    answer={answer}
                    onAnswer={setAnswer}
                    onClose={onClose}
                />
            )}
        </Dialog>
    );
}

/** Mounted with every opening, so each one compares and waits again. */
function RestoreForm({
    service,
    backup,
    places,
    start,
    reason,
    hasDraft,
    answer,
    onAnswer,
    onClose,
}: Omit<Parameters<typeof RestoreDialog>[0], 'backup'> & {
    backup: RestoredBackup;
    answer: Answer | null;
    onAnswer: (answer: Answer | null) => void;
}) {
    const form = useRef<FormComponentRef>(null);
    const [unanswered, setUnanswered] = useState(false);
    const [asked, setAsked] = useState(0);
    const compareAgain = () => setAsked((times) => times + 1);

    useEffect(() => {
        let isOver = false;
        onAnswer(null);
        setUnanswered(false);
        void sendJson<Answer>('GET', `/backups/${backup.uuid}/comparison`).then(({ ok, body }) => {
            if (isOver) return;
            if (ok) onAnswer(body);
            else setUnanswered(true);
        });
        return () => {
            isOver = true;
        };
    }, [backup.uuid, asked, onAnswer]);

    const comparison = answer && 'level' in answer ? answer : null;
    const refusal = answer && 'error' in answer ? answer.error : null;
    const level = comparison?.level ?? 'none';
    const blocked = reason ?? refusal;
    const isUntold = comparison !== null && isOnlyUntold(backup, comparison);
    const noticeId = useId();
    const describedBy = level === 'none' ? undefined : noticeId;

    return (
        <Form
            ref={form}
            action={`/backups/${backup.uuid}/restores`}
            method="post"
            className="space-y-4"
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            // Somebody saved the service since it was compared.
            onError={(errors) => 'accepts' in errors && compareAgain()}
        >
            {({ errors, processing }) => (
                <>
                    <input type="hidden" name="accepts" value={level} />
                    {comparison && (
                        <ComparisonNotice id={noticeId} comparison={comparison}>
                            {level === 'major'
                                ? `Restoring it can leave ${service.name} without usable data.`
                                : isUntold
                                  ? 'Its volumes fit.'
                                  : `The backup differs from ${service.name} as it is saved now.`}
                        </ComparisonNotice>
                    )}
                    {!answer && !unanswered && (
                        <p role="status" className="text-sm text-fg-muted">
                            Comparing it with {service.name}…
                        </p>
                    )}
                    {unanswered && (
                        <div role="alert" className="flex flex-wrap items-center gap-3 text-sm">
                            <p className="text-danger">The hub did not compare it with {service.name}.</p>
                            <Button type="button" variant="ghost" size="sm" onClick={compareAgain}>
                                Try again
                            </Button>
                        </div>
                    )}
                    <p className="text-sm text-fg-muted">
                        Replaces the data in {service.name}&apos;s volumes with this backup&apos;s, then deploys the
                        saved Compose file. Changes since then are lost. If the restore fails before all of it is
                        unpacked, nothing changes.
                    </p>
                    {hasDraft && (
                        <p className="text-sm text-warning">
                            This service has a draft that is not saved. The restore doesn&apos;t use it.
                        </p>
                    )}
                    <SelectField
                        name="server"
                        label="Restore on"
                        defaultValue={start}
                        options={places}
                        hint="On another machine, the service moves there. What runs on the old one stays until you remove it."
                        error={errors.server}
                    />
                    <Reason>{blocked}</Reason>
                    <div className="flex flex-wrap justify-end gap-2">
                        <Button type="button" variant="ghost" onClick={onClose}>
                            Cancel
                        </Button>
                        {level === 'major' && !blocked ? (
                            <WaitButton
                                seconds={8}
                                resetKey={`${backup.uuid} ${asked}`}
                                describedBy={describedBy}
                                disabled={processing}
                                onClick={() => form.current?.submit()}
                            >
                                {processing ? 'Restoring…' : 'Restore anyway'}
                            </WaitButton>
                        ) : (
                            <Button
                                variant="danger"
                                aria-describedby={describedBy}
                                disabled={processing || !comparison}
                                reason={blocked}
                            >
                                {processing
                                    ? 'Restoring…'
                                    : level === 'slight' && !isUntold
                                      ? 'Restore at my own risk'
                                      : 'Restore'}
                            </Button>
                        )}
                    </div>
                </>
            )}
        </Form>
    );
}
