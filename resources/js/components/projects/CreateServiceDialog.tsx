import { Form, usePage } from '@inertiajs/react';

import Field from '@/components/Field';
import { THIS_MACHINE } from '@/components/servers/MachineName';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';
import { useOpenings } from '@/lib/last';
import type { ThisMachine } from '@/types/inventories';

/** Names a new service and picks its machine. What it runs is the next question, on its own page. */
export default function CreateServiceDialog({
    project,
    servers,
    open,
    onClose,
}: {
    project: string;
    servers: { uuid: string; name: string }[];
    open: boolean;
    onClose: () => void;
}) {
    const { this_machine } = usePage<{ this_machine?: ThisMachine }>().props;
    const here = this_machine ? `${THIS_MACHINE} (${this_machine.name})` : THIS_MACHINE;

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Create service"
            description="Its Compose file or Git repository comes next. Nothing runs until you deploy."
        >
            <Form key={useOpenings(open)} action={`/projects/${project}/services`} method="post" className="space-y-3">
                {({ errors, processing }) => (
                    <>
                        <Field label="Name" name="name" placeholder="Blog" maxLength={60} error={errors.name} />
                        <SelectField
                            label="Machine"
                            name="server"
                            defaultValue="local"
                            options={[
                                { value: 'local', label: here },
                                ...servers.map(({ uuid, name }) => ({ value: uuid, label: name })),
                            ]}
                            error={errors.server}
                        />
                        <Field
                            label="Summary (optional)"
                            name="summary"
                            placeholder="Notes and recipes"
                            maxLength={200}
                            error={errors.summary}
                        />
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Creating…' : 'Create service'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
