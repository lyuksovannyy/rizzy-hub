import { Form, Link } from '@inertiajs/react';
import { useId, useState } from 'react';
import type { ReactNode } from 'react';

import { BackupScheduleFields, WhenItStarts } from '@/components/BackupScheduleForm';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import { inShort, pushedOut } from '@/lib/backups';
import type { BackupPlan, BackupSettings } from '@/types/backups';

/** Whether a service is backed up by itself, and with whose settings. */
export default function BackupPlanForm({
    service,
    project,
    plan,
    timezone,
    noStorage,
}: {
    service: { uuid: string; name: string };
    project: { uuid: string; name: string };
    plan: BackupPlan;
    timezone: string;
    /** There is no S3 destination, so nothing can be switched on. */
    noStorage: boolean;
}) {
    const [enabled, setEnabled] = useState(plan.enabled);
    const [inherits, setInherits] = useState(plan.inherits);
    const [own, setOwn] = useState<BackupSettings>({ schedule: plan.schedule, hour: plan.hour, keep: plan.keep });
    const chosen = inherits ? plan.project : own;
    const gone = pushedOut([plan.kept], chosen.keep, plan.keep);

    return (
        <Form
            action={`/services/${service.uuid}/backup-schedule`}
            method="put"
            className="card space-y-4"
            options={{ preserveScroll: true }}
        >
            {({ errors, processing }) => (
                <>
                    <div className="space-y-1.5">
                        <label className="tap-line flex items-center gap-3 text-sm">
                            <Checkbox
                                checked={enabled}
                                disabled={noStorage && !plan.enabled}
                                aria-describedby="backs-up-help"
                                onCheckedChange={setEnabled}
                            />
                            <span className="font-medium">Back up this service</span>
                        </label>
                        <p id="backs-up-help" className="max-w-prose pl-8 text-xs text-fg-muted pointer-coarse:pl-9">
                            {noStorage ? (
                                <span className="text-warning">
                                    Backups need an S3 destination.{' '}
                                    <Link href="/s3" className="underline">
                                        Add one
                                    </Link>{' '}
                                    {plan.enabled ? 'so they have somewhere to go.' : 'to turn them on.'}
                                </span>
                            ) : (
                                'Its containers stop while their volumes are copied, then start again. Uploads happen after that.'
                            )}
                        </p>
                        <input type="hidden" name="enabled" value={enabled ? '1' : '0'} />
                    </div>

                    <fieldset className="space-y-2">
                        <legend className="label">When, and how many</legend>
                        <Choice
                            value="1"
                            checked={inherits}
                            onChoose={() => setInherits(true)}
                            label="Use the project's settings"
                            help={
                                <>
                                    {inShort(plan.project)}. Follows{' '}
                                    <Link
                                        href={`/projects/${project.uuid}`}
                                        className="text-accent-ink hover:underline"
                                    >
                                        {project.name}
                                    </Link>{' '}
                                    when they change there.
                                </>
                            }
                        />
                        <Choice
                            value="0"
                            checked={!inherits}
                            onChoose={() => setInherits(false)}
                            label="Own settings"
                        />
                    </fieldset>
                    {!inherits && (
                        <div className="max-w-2xl sm:pl-8">
                            <BackupScheduleFields
                                settings={own}
                                errors={errors}
                                onChange={(changed) => setOwn({ ...own, ...(changed as Partial<BackupSettings>) })}
                            />
                        </div>
                    )}

                    {gone > 0 && (
                        <p role="status" className="text-sm text-warning">
                            {gone === 1
                                ? 'The next good backup deletes the oldest one from every destination.'
                                : `The next good backup deletes the ${gone} oldest from every destination.`}
                        </p>
                    )}
                    <p className="max-w-prose text-xs text-fg-muted">
                        {enabled ? (
                            <WhenItStarts hour={chosen.hour} timezone={timezone} />
                        ) : (
                            'Off: only backups you make yourself. The number to keep counts for those too.'
                        )}
                    </p>
                    <Button variant="ghost" disabled={processing}>
                        {processing ? 'Saving…' : 'Save'}
                    </Button>
                </>
            )}
        </Form>
    );
}

function Choice({
    value,
    checked,
    onChoose,
    label,
    help,
}: {
    value: string;
    checked: boolean;
    onChoose: () => void;
    label: string;
    help?: ReactNode;
}) {
    const id = useId();

    return (
        <div>
            <label className="flex min-h-7 cursor-pointer items-center gap-3 text-sm pointer-coarse:min-h-11">
                <input
                    type="radio"
                    name="inherits"
                    value={value}
                    checked={checked}
                    onChange={onChoose}
                    aria-describedby={help ? id : undefined}
                    className="size-5 shrink-0 accent-inverse pointer-coarse:size-6"
                />
                <span className="font-medium">{label}</span>
            </label>
            {help && (
                <p id={id} className="pl-8 text-xs text-fg-muted first-letter:uppercase pointer-coarse:pl-9">
                    {help}
                </p>
            )}
        </div>
    );
}
