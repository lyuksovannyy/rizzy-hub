import { Form, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { BackupScheduleFields, WhenItStarts } from '@/components/BackupScheduleForm';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { pushedOut } from '@/lib/backups';
import { useOpenings } from '@/lib/last';
import type { SharedProps } from '@/types';
import type { ProjectBackups } from '@/types/backups';

interface Props {
    project: { uuid: string; name: string } & ProjectBackups;
    /** How many good backups each service that follows these settings has. */
    followers: number[];
    open: boolean;
    onClose: () => void;
}

/** What a project's new services start with, and what its services follow unless they have their own. */
export default function BackupSettingsDialog(props: Props) {
    return <Editor key={useOpenings(props.open)} {...props} />;
}

function Editor({ project, followers, open, onClose }: Props) {
    const { hubTimezone } = usePage<SharedProps>().props;
    const [enabled, setEnabled] = useState(project.backup_enabled);
    const [settings, setSettings] = useState({
        schedule: project.backup_schedule,
        hour: project.backup_hour,
        keep: project.backup_keep,
    });
    const gone = pushedOut(followers, settings.keep, project.backup_keep);
    const follow = followers.length;

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Backup settings"
            description={`For the services of ${project.name} that have no settings of their own${follow > 0 ? `: ${follow} now` : ''}.`}
            dirty={enabled !== project.backup_enabled}
        >
            <Form
                action={`/projects/${project.uuid}/backup-settings`}
                method="put"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <div>
                            <label className="tap-line flex items-center gap-3 text-sm">
                                <Checkbox
                                    checked={enabled}
                                    aria-describedby="new-services-help"
                                    onCheckedChange={setEnabled}
                                />
                                <span className="font-medium">New services start with backups on</span>
                            </label>
                            <p id="new-services-help" className="pl-8 text-xs text-fg-muted pointer-coarse:pl-9">
                                Services that exist keep their own choice.
                            </p>
                            <input type="hidden" name="enabled" value={enabled ? '1' : '0'} />
                        </div>
                        <BackupScheduleFields
                            settings={settings}
                            errors={errors}
                            onChange={(changed) =>
                                setSettings({ ...settings, ...(changed as Partial<typeof settings>) })
                            }
                        />
                        {gone > 0 && (
                            <p role="status" className="text-sm text-warning">
                                {gone === 1
                                    ? 'One older backup is deleted from every destination'
                                    : `${gone} older backups are deleted from every destination`}
                                , each after the next good backup of its service.
                            </p>
                        )}
                        <p className="text-xs text-fg-muted">
                            <WhenItStarts hour={settings.hour} timezone={hubTimezone ?? 'UTC'} />
                        </p>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Saving…' : 'Save settings'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
