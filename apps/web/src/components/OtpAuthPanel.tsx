'use client';

import React, { useRef, useState } from 'react';
import type { ConfirmationResult, RecaptchaVerifier } from 'firebase/auth';
import {
  AlertTriangle,
  ArrowRight,
  KeyRound,
  Loader2,
  Phone,
  Send,
  User as UserIcon,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { FormField } from '@/components/ui/form-field';
import { useCleanSavar } from '@/context/CleanSavarContext';
import { ApiError, loginWithFirebaseToken } from '@/lib/api-client';
import {
  createRecaptchaVerifier,
  isFirebaseClientConfigured,
  sendFirebasePhoneOtp,
  signInWithGoogle,
} from '@/lib/firebase-client';
import { SAVAR_WARDS_SEED } from '@/lib/savar-data';
import type { AuthSession, UserRole } from '@/lib/types';
import { normalizeBdPhone, toBanglaDigits } from '@/lib/utils';

interface OtpAuthPanelProps {
  onSuccess?: (session: AuthSession) => void;
  titleId?: string;
  initialRole?: UserRole;
}

function toE164BdPhone(normalized: string): string {
  const digits = normalized.replace(/\D/g, '');
  return `+88${digits}`;
}

export function OtpAuthPanel({ onSuccess, titleId }: OtpAuthPanelProps) {
  const { applyAuthSession, wards, authPromptReason } = useCleanSavar();

  const [fullName, setFullName] = useState<string>('');
  const [phoneInput, setPhoneInput] = useState<string>('');
  const [wardId, setWardId] = useState<number | ''>(SAVAR_WARDS_SEED[2]?.id ?? 3);

  const [phoneTouched, setPhoneTouched] = useState<boolean>(false);
  const [otpInput, setOtpInput] = useState<string>('');
  const [confirmationResult, setConfirmationResult] = useState<ConfirmationResult | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [isSendingOtp, setIsSendingOtp] = useState<boolean>(false);
  const [isSubmitting, setIsSubmitting] = useState<boolean>(false);

  const recaptchaRef = useRef<RecaptchaVerifier | null>(null);
  const recaptchaContainerId = titleId ? `${titleId}-recaptcha` : 'cs-firebase-recaptcha';

  const normalizedPhone = normalizeBdPhone(phoneInput);

  const phoneError =
    phoneTouched && !normalizedPhone
      ? 'সঠিক বাংলাদেশি মোবাইল নম্বর দিন (যেমন: 01715-883210)।'
      : undefined;

  async function handleSendPhoneOtp(e: React.FormEvent) {
    e.preventDefault();
    setPhoneTouched(true);
    setFormError(null);
    setStatusMessage(null);

    if (!normalizedPhone) {
      setFormError('অনুগ্রহ করে সঠিক ১১ সংখ্যার বাংলাদেশি মোবাইল নম্বর লিখুন (যেমন: 01715-883210)।');
      return;
    }
    if (!isFirebaseClientConfigured()) {
      setFormError('Firebase ক্লায়েন্ট কনফিগারেশন সেট করা নেই।');
      return;
    }

    setIsSendingOtp(true);
    try {
      recaptchaRef.current?.clear();
      const verifier = createRecaptchaVerifier(recaptchaContainerId);
      recaptchaRef.current = verifier;
      const result = await sendFirebasePhoneOtp(toE164BdPhone(normalizedPhone), verifier);
      setConfirmationResult(result);
      setStatusMessage(`${toBanglaDigits(normalizedPhone)} নম্বরে ৬ সংখ্যার যাচাইকরণ কোড পাঠানো হয়েছে।`);
    } catch (err: unknown) {
      console.error('Firebase Phone OTP send error:', err);
      setFormError(
        err instanceof Error
          ? err.message
          : 'OTP পাঠানো যায়নি। অনুগ্রহ করে কিছুক্ষণ পর আবার চেষ্টা করুন।',
      );
    } finally {
      setIsSendingOtp(false);
    }
  }

  async function handleVerifyPhoneOtp(e: React.FormEvent) {
    e.preventDefault();
    setFormError(null);

    if (!confirmationResult) {
      setFormError('প্রথমে আপনার মোবাইল নম্বরে OTP পাঠান।');
      return;
    }
    const cleanOtp = otpInput.trim();
    if (!/^\d{6}$/.test(cleanOtp)) {
      setFormError('৬ সংখ্যার সঠিক OTP কোড দিন।');
      return;
    }

    const validWardId =
      wardId !== '' && !isNaN(Number(wardId)) && Number(wardId) > 0
        ? Number(wardId)
        : undefined;

    setIsSubmitting(true);
    try {
      const cred = await confirmationResult.confirm(cleanOtp);
      const idToken = await cred.user.getIdToken();
      const session = await loginWithFirebaseToken({
        idToken,
        fullName: fullName.trim() || cred.user.displayName || undefined,
        wardId: validWardId,
      });
      await applyAuthSession(session);
      onSuccess?.(session);
    } catch (err: unknown) {
      console.error('Firebase Phone OTP verify error:', err);
      const errorMessage =
        err instanceof ApiError
          ? err.messageBn
          : err instanceof Error
            ? err.message
            : 'OTP যাচাই করা যায়নি। আবার চেষ্টা করুন।';
      setFormError(errorMessage);
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleGoogleAuthSubmit() {
    setFormError(null);
    setStatusMessage(null);

    if (!isFirebaseClientConfigured()) {
      setFormError('Firebase ক্লায়েন্ট কনফিগারেশন সেট করা নেই।');
      return;
    }

    const trimmedName = fullName.trim();
    const validWardId =
      wardId !== '' && !isNaN(Number(wardId)) && Number(wardId) > 0
        ? Number(wardId)
        : undefined;

    setIsSubmitting(true);
    try {
      const cred = await signInWithGoogle();
      const idToken = await cred.user.getIdToken();
      const finalName = trimmedName || cred.user.displayName || undefined;

      const session = await loginWithFirebaseToken({
        idToken,
        fullName: finalName,
        wardId: validWardId,
      });

      await applyAuthSession(session);
      onSuccess?.(session);
    } catch (err: unknown) {
      console.error('Firebase Google Sign-in failed:', err);
      const errorMessage =
        err instanceof ApiError
          ? err.messageBn
          : err instanceof Error
            ? err.message
            : 'Google সাইন-ইন প্রক্রিয়া সম্পন্ন করা যায়নি। অনুগ্রহ করে পুনরায় চেষ্টা করুন।';
      setFormError(errorMessage);
    } finally {
      setIsSubmitting(false);
    }
  }

  const wardList = wards.length > 0 ? wards : SAVAR_WARDS_SEED;

  return (
    <div className="space-y-4">
      <div id={recaptchaContainerId} />

      {authPromptReason ? (
        <div className="rounded-md border border-[#BBF7D0] bg-[#F0FDF4] px-3.5 py-2.5 text-xs font-medium text-[#14532D]">
          {authPromptReason}
        </div>
      ) : null}

      {statusMessage ? (
        <div className="rounded-md border border-[#BBF7D0] bg-[#F0FDF4] px-3.5 py-2.5 text-xs font-medium text-[#14532D]">
          {statusMessage}
        </div>
      ) : null}

      {formError ? (
        <div
          role="alert"
          className="rounded-lg border border-[#FECACA] bg-[#FEF2F2] px-3.5 py-2.5 text-xs font-medium text-[#B91C1C] flex items-start gap-2"
        >
          <AlertTriangle className="h-4 w-4 mt-0.5 shrink-0" aria-hidden="true" />
          <span>{formError}</span>
        </div>
      ) : null}

      <form
        onSubmit={confirmationResult ? handleVerifyPhoneOtp : handleSendPhoneOtp}
        noValidate
        className="space-y-3.5"
      >
        <FormField
          id={titleId ? `${titleId}-phone` : 'auth-phone-input'}
          label="মোবাইল নম্বর"
          required
          error={phoneError}
        >
          {(a11y) => (
            <div className="relative">
              <input
                {...a11y}
                type="tel"
                inputMode="tel"
                autoComplete="tel-national"
                placeholder="01715-883210"
                value={phoneInput}
                data-touched={phoneTouched ? 'true' : 'false'}
                onChange={(e) => {
                  setPhoneInput(e.target.value);
                  setFormError(null);
                }}
                onBlur={() => setPhoneTouched(true)}
                className="cs-input pl-9 font-metric text-sm"
              />
              <Phone
                className="pointer-events-none absolute top-3 left-3 h-4 w-4 text-[#64748B]"
                aria-hidden="true"
              />
            </div>
          )}
        </FormField>

        <FormField
          id={titleId ? `${titleId}-name` : 'auth-name-input'}
          label="আপনার পূর্ণ নাম"
        >
          {(a11y) => (
            <div className="relative">
              <input
                {...a11y}
                type="text"
                autoComplete="name"
                placeholder="যেমন: মো. রাফি আহমেদ (ঐচ্ছিক)"
                value={fullName}
                onChange={(e) => {
                  setFullName(e.target.value);
                  setFormError(null);
                }}
                className="cs-input pl-9 text-sm"
              />
              <UserIcon
                className="pointer-events-none absolute top-3 left-3 h-4 w-4 text-[#64748B]"
                aria-hidden="true"
              />
            </div>
          )}
        </FormField>

        <FormField
          id={titleId ? `${titleId}-ward` : 'auth-ward-select'}
          label="সাভার এলাকা / ওয়ার্ড (ঐচ্ছিক)"
        >
          {(a11y) => (
            <select
              {...a11y}
              value={wardId}
              onChange={(e) =>
                setWardId(e.target.value === '' ? '' : Number(e.target.value))
              }
              className="cs-input text-xs"
            >
              <option value="">ওয়ার্ড নম্বর বা এলাকা নির্বাচন করুন (ঐচ্ছিক)</option>
              {wardList.map((ward) => (
                <option key={ward.id} value={ward.id}>
                  {ward.name_bn}
                </option>
              ))}
            </select>
          )}
        </FormField>

        {confirmationResult ? (
          <FormField
            id={titleId ? `${titleId}-otp` : 'auth-otp-input'}
            label="৬ সংখ্যার OTP কোড"
            required
          >
            {(a11y) => (
              <div className="relative">
                <input
                  {...a11y}
                  type="text"
                  inputMode="numeric"
                  maxLength={6}
                  placeholder="123456"
                  value={otpInput}
                  onChange={(e) => {
                    setOtpInput(e.target.value);
                    setFormError(null);
                  }}
                  className="cs-input pl-9 font-metric text-sm tracking-widest"
                />
                <KeyRound
                  className="pointer-events-none absolute top-3 left-3 h-4 w-4 text-[#64748B]"
                  aria-hidden="true"
                />
              </div>
            )}
          </FormField>
        ) : null}

        <Button
          type="submit"
          size="lg"
          className="w-full"
          disabled={isSendingOtp || isSubmitting}
        >
          {isSendingOtp || isSubmitting ? (
            <>
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
              {confirmationResult ? 'OTP যাচাই হচ্ছে...' : 'OTP পাঠানো হচ্ছে...'}
            </>
          ) : confirmationResult ? (
            <>
              <KeyRound className="h-4 w-4" aria-hidden="true" />
              OTP যাচাই করে লগইন করুন
            </>
          ) : (
            <>
              <Send className="h-4 w-4" aria-hidden="true" />
              মোবাইলে OTP পাঠান
            </>
          )}
        </Button>

        <div className="relative flex items-center justify-center py-1">
          <div className="w-full border-t border-[#E2E8F0]" />
          <span className="bg-white px-3 text-[11px] font-medium text-[#64748B]">অথবা</span>
        </div>

        <Button
          type="button"
          size="lg"
          onClick={() => void handleGoogleAuthSubmit()}
          className="w-full bg-white text-[#0F172A] border border-[#CBD5E1] hover:bg-[#F8FAFC] hover:border-[#94A3B8] shadow-xs py-3 h-auto"
          disabled={isSubmitting || isSendingOtp}
        >
          <span className="flex items-center justify-center gap-2.5 font-semibold text-sm">
            <svg className="h-5 w-5 shrink-0" viewBox="0 0 24 24" aria-hidden="true">
              <path
                fill="#4285F4"
                d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92c-.26 1.37-1.04 2.53-2.21 3.31v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.09z"
              />
              <path
                fill="#34A853"
                d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z"
              />
              <path
                fill="#FBBC05"
                d="M5.84 14.09c-.22-.66-.35-1.36-.35-2.09s.13-1.43.35-2.09V7.06H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.94l2.85-2.22.81-.63z"
              />
              <path
                fill="#EA4335"
                d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.06l3.66 2.84c.87-2.6 3.3-4.52 6.16-4.52z"
              />
            </svg>
            Google দিয়ে সাইন-ইন করুন
            <ArrowRight className="h-4 w-4 text-[#64748B]" aria-hidden="true" />
          </span>
        </Button>
      </form>
    </div>
  );
}
