import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import SelectField from '@/components/ui/SelectField';
import { clock } from '@/lib/backups';
import type { BackupSettings } from '@/types/backups';

const hours = Array.from({ length: 24 }, (_, hour) => ({ value: String(hour), label: clock(hour) }));
const schedules = [
    { value: 'daily', label: 'Daily' },
    { value: 'weekly', label: 'Weekly' },
];

type Settings = Omit<BackupSettings, 'schedule'> & { schedule: BackupSettings['schedule'] | 'off' };

/** How often, when and how many: the fields of every backup schedule. */
export function BackupScheduleFields({
    settings,
    errors,
    canBeOff = false,
    onChange,
}: {
    settings: Settings;
    errors: Partial<Record<string, string>>;
    /** Whether "Off" is a schedule. A service has a switch for that. */
    canBeOff?: boolean;
    onChange?: (changed: Partial<Settings>) => void;
}) {
    return (
        <div className="grid gap-3 sm:grid-cols-3">
            <SelectField
                label="Schedule"
                name="schedule"
                defaultValue={settings.schedule}
                options={canBeOff ? [...schedules, { value: 'off', label: 'Off' }] : schedules}
                onChange={(event) => onChange?.({ schedule: event.target.value as Settings['schedule'] })}
                error={errors.schedule}
            />
            <SelectField
                label="At"
                name="hour"
                defaultValue={String(settings.hour)}
                options={hours}
                onChange={(event) => onChange?.({ hour: Number(event.target.value) })}
                error={errors.hour}
            />
            <Field
                label="Backups to keep"
                name="keep"
                type="number"
                inputMode="numeric"
                min={1}
                max={365}
                defaultValue={settings.keep}
                placeholder="3"
                onInput={(event) => onChange?.({ keep: event.currentTarget.valueAsNumber })}
                error={errors.keep}
            />
        </div>
    );
}

export function WhenItStarts({ hour, timezone }: { hour: number; timezone: string }) {
    return (
        <>
            Starts within four hours after {clock(hour)} {timezone}. A night the hub was down is skipped rather than run
            during the day.
        </>
    );
}

/** The schedule of a database the hub runs. */
export default function BackupScheduleForm({
    action,
    timezone,
    ...settings
}: Settings & { action: string; timezone: string }) {
    return (
        <Form action={action} method="put" className="space-y-3" options={{ preserveScroll: true }}>
            {({ errors, processing }) => (
                <>
                    <div className="max-w-2xl">
                        <BackupScheduleFields settings={settings} errors={errors} canBeOff />
                    </div>
                    <p className="text-xs text-fg-muted">
                        <WhenItStarts hour={settings.hour} timezone={timezone} />
                    </p>
                    <Button variant="ghost" disabled={processing}>
                        {processing ? 'Saving…' : 'Save'}
                    </Button>
                </>
            )}
        </Form>
    );
}
