import { Form } from '@inertiajs/react';

import Button from '@/components/ui/Button';

const hours = Array.from({ length: 24 }, (_, hour) => hour);

export default function BackupScheduleForm({
    action,
    schedule,
    keep,
    hour,
    timezone,
    children,
}: {
    action: string;
    schedule: string;
    keep: number;
    hour: number;
    timezone: string;
    children?: React.ReactNode;
}) {
    return (
        <Form
            action={action}
            method="put"
            className="flex flex-wrap items-end gap-2"
            options={{ preserveScroll: true }}
        >
            {({ errors, processing }) => (
                <>
                    <label className="block">
                        <span className="label">Schedule</span>
                        <select name="schedule" className="input" defaultValue={schedule}>
                            <option value="daily">Daily</option>
                            <option value="weekly">Weekly</option>
                            <option value="off">Off</option>
                        </select>
                    </label>
                    <label className="block">
                        <span className="label">At</span>
                        <select name="hour" className="input" defaultValue={hour}>
                            {hours.map((h) => (
                                <option key={h} value={h}>
                                    {String(h).padStart(2, '0')}:00
                                </option>
                            ))}
                        </select>
                    </label>
                    <label className="block w-28">
                        <span className="label">Keep</span>
                        <input name="keep" type="number" min={1} max={365} className="input" defaultValue={keep} />
                    </label>
                    <Button variant="ghost" disabled={processing}>
                        Save
                    </Button>
                    {(errors.schedule || errors.keep || errors.hour) && (
                        <p className="error">{errors.schedule ?? errors.keep ?? errors.hour}</p>
                    )}
                    <p className="w-full text-xs text-fg-subtle">
                        Starts within four hours after {String(hour).padStart(2, '0')}:00 {timezone}; a night the hub
                        was down is skipped rather than run during the day. {children}
                    </p>
                </>
            )}
        </Form>
    );
}
