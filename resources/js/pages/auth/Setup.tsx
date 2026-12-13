import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import AuthLayout from '@/layouts/AuthLayout';

export default function Setup() {
    return (
        <AuthLayout
            title="Claim this hub"
            subtitle="Create the first account. The setup code is printed in the server log."
        >
            <Form action="/setup" method="post" noValidate className="space-y-3">
                {({ errors, processing }) => (
                    <>
                        <Field label="Setup code" name="code" autoComplete="off" error={errors.code} />
                        <Field label="Name" name="name" autoComplete="name" error={errors.name} />
                        <Field label="Email" name="email" type="email" autoComplete="email" error={errors.email} />
                        <Field
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="new-password"
                            error={errors.password}
                        />
                        <Field
                            label="Repeat password"
                            name="password_confirmation"
                            type="password"
                            autoComplete="new-password"
                        />
                        <button className="btn w-full" disabled={processing}>
                            Create account
                        </button>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
