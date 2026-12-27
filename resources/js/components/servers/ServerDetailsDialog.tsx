import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import LookFields, { sameLook } from '@/components/ui/LookFields';
import { useLast, useOpenings } from '@/lib/last';
import type { Look } from '@/types/look';

type Details = { uuid: string; name: string } & Look;

/** The name, icon and colour of a server: the one place its name is changed. */
export default function ServerDetailsDialog(props: { server: Details | null; onClose: () => void }) {
    return <Editor key={useOpenings(props.server !== null)} {...props} />;
}

function Editor({ server, onClose }: { server: Details | null; onClose: () => void }) {
    const shown = useLast(server);
    const [before] = useState<Look>({ icon: shown?.icon ?? null, color: shown?.color ?? null });
    const [look, setLook] = useState(before);

    return (
        <Dialog
            open={server !== null}
            onClose={onClose}
            title="Edit details"
            description="Only what the hub shows. The machine keeps its own host name."
            dirty={!sameLook(look, before)}
        >
            {shown && (
                <Form
                    action={`/servers/${shown.uuid}/details`}
                    method="put"
                    options={{ preserveScroll: true }}
                    onSuccess={onClose}
                    className="space-y-3"
                >
                    {({ errors, processing }) => (
                        <>
                            <Field
                                label="Name"
                                name="name"
                                defaultValue={shown.name}
                                placeholder="nas"
                                maxLength={100}
                                error={errors.name}
                            />
                            <LookFields look={look} onChange={setLook} fallback="servers" errors={errors} />
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>{processing ? 'Saving…' : 'Save details'}</Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
