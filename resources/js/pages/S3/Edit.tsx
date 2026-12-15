import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import PageHeader from '@/components/ui/PageHeader';
import { Checkbox } from '@/components/ui/base/checkbox';
import AppLayout from '@/layouts/AppLayout';
import type { S3Destination } from '@/types';

export default function S3Edit({ destination: d }: { destination: S3Destination }) {
    return (
        <AppLayout title={`Edit ${d.name}`}>
            <PageHeader back={{ href: '/s3', label: 'S3' }} icon="s3" title={d.name} />
            <Form action={`/s3/${d.uuid}`} method="put" className="card max-w-xl space-y-3">
                {({ errors, processing }) => (
                    <>
                        <Field label="Name" name="name" defaultValue={d.name} maxLength={100} error={errors.name} />
                        <Field label="Endpoint" name="endpoint" defaultValue={d.endpoint} error={errors.endpoint} />
                        <div className="grid grid-cols-2 gap-2">
                            <Field label="Bucket" name="bucket" defaultValue={d.bucket} error={errors.bucket} />
                            <Field label="Region" name="region" defaultValue={d.region} error={errors.region} />
                        </div>
                        <Field
                            label="Access key"
                            name="access_key"
                            defaultValue={d.access_key}
                            error={errors.access_key}
                        />
                        <Field
                            label="Secret key"
                            name="secret_key"
                            type="password"
                            autoComplete="off"
                            placeholder="Leave empty to keep the stored secret"
                            error={errors.secret_key}
                        />
                        <label className="flex items-center gap-2 text-sm text-fg-muted">
                            <Checkbox name="path_style" value="1" defaultChecked={d.path_style} />
                            Path-style URLs
                        </label>
                        <button className="btn" disabled={processing}>
                            Save
                        </button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}
