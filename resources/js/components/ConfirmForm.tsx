import { Form } from '@inertiajs/react';
import type { FormComponentRef } from '@inertiajs/core';
import { useRef } from 'react';
import type { ComponentProps } from 'react';

import { confirmFirst } from '@/lib/confirm';

/** An Inertia <Form> that asks in the panel's own dialog before it submits. */
export default function ConfirmForm({
    question,
    confirmLabel,
    ...props
}: Omit<ComponentProps<typeof Form>, 'onBefore' | 'ref'> & { question: string; confirmLabel?: string }) {
    const form = useRef<FormComponentRef>(null);

    return (
        <Form
            {...props}
            ref={form}
            onBefore={confirmFirst(question, () => form.current?.submit(), { action: confirmLabel })}
        />
    );
}
