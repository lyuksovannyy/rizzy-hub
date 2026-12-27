import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import type { IconFallback } from '@/components/ui/EntityIcon';
import LookFields, { sameLook } from '@/components/ui/LookFields';
import { useOpenings } from '@/lib/last';
import type { Look } from '@/types/look';

interface Props {
    service: { uuid: string; name: string; summary: string | null } & Look;
    /** What it is drawn with while nobody chose an icon: its app's logo, for one from the catalog. */
    fallback: IconFallback;
    open: boolean;
    onClose: () => void;
}

/** The name, summary, icon and colour of a service. Nothing of it touches what runs. */
export default function ServiceDetailsDialog(props: Props) {
    return <Editor key={useOpenings(props.open)} {...props} />;
}

function Editor({ service, fallback, open, onClose }: Props) {
    const [before] = useState<Look>({ icon: service.icon, color: service.color });
    const [look, setLook] = useState(before);

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Edit details"
            description="Only what the hub shows. Its containers, volumes and .internal name stay as they are."
            dirty={!sameLook(look, before)}
        >
            <Form
                action={`/services/${service.uuid}/details`}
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
                            defaultValue={service.name}
                            placeholder="Blog"
                            maxLength={60}
                            error={errors.name}
                        />
                        <Field
                            label="Summary (optional)"
                            name="summary"
                            defaultValue={service.summary ?? ''}
                            placeholder="Notes and recipes"
                            maxLength={200}
                            error={errors.summary}
                        />
                        <LookFields look={look} onChange={setLook} fallback={fallback} errors={errors} />
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Saving…' : 'Save details'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
