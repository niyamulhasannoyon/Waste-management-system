import React from 'react';
import { renderToString } from 'react-dom/server';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { OtpAuthPanel } from '@/components/OtpAuthPanel';
import { RelativeTimeBn } from '@/components/ui/relative-time';
import PickupPage from '@/app/pickup/page';
import PartnerPage from '@/app/partner/page';
import { ANALYTICS_SEED, LOTS_SEED, SAVAR_WARDS_SEED } from '@/lib/savar-data';
import type { AuthSession, RecyclableLotRecord } from '@/lib/types';

// Mock Next navigation primitives cleanly
vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  usePathname: () => '/',
  useSearchParams: () => new URLSearchParams(),
}));

const mockRequestOtp = vi.fn();
const mockVerifyOtp = vi.fn();
const mockLoginWithFirebaseToken = vi.fn();
const mockLoginWithGoogleAuth = vi.fn();
const mockCreatePickup = vi.fn();
const mockFetchPickups = vi.fn();
const mockFetchRecyclableLots = vi.fn();
const mockClaimRecyclableLot = vi.fn();

vi.mock('@/lib/google-cloud-client', () => ({
  signInWithGoogleCloud: vi.fn().mockResolvedValue({
    accessToken: 'mock-gcp-access-token',
    userEmail: 'user@example.com',
    userName: 'রাফি আহমেদ',
  }),
}));

vi.mock('@/lib/firebase-client', () => ({
  signInWithGoogle: vi.fn().mockResolvedValue({
    user: {
      getIdToken: vi.fn().mockResolvedValue('mock-google-id-token'),
      displayName: 'রাফি আহমেদ',
      email: 'user@example.com',
    },
  }),
  createRecaptchaVerifier: vi.fn().mockReturnValue({ clear: vi.fn() }),
  sendFirebasePhoneOtp: vi.fn(),
  isFirebaseClientConfigured: () => true,
  signOutFirebaseUser: vi.fn(),
  subscribeToFirebaseUser: vi.fn().mockReturnValue(() => {}),
}));

vi.mock('@/lib/api-client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/lib/api-client')>();
  return {
    ...actual,
    requestOtp: (...args: unknown[]) => mockRequestOtp(...args),
    verifyOtp: (...args: unknown[]) => mockVerifyOtp(...args),
    loginWithFirebaseToken: (...args: unknown[]) => mockLoginWithFirebaseToken(...args),
    loginWithGoogleAuth: (...args: unknown[]) => mockLoginWithGoogleAuth(...args),
    createPickup: (...args: unknown[]) => mockCreatePickup(...args),
    fetchPickups: (...args: unknown[]) => mockFetchPickups(...args),
    fetchRecyclableLots: (...args: unknown[]) => mockFetchRecyclableLots(...args),
    claimRecyclableLot: (...args: unknown[]) => mockClaimRecyclableLot(...args),
  };
});

let mockSession: AuthSession | null = null;
const mockOpenAuthModal = vi.fn();
const mockApplyAuthSession = vi.fn();
const mockRefreshPublicData = vi.fn().mockResolvedValue(undefined);
const mockAnnounce = vi.fn();

vi.mock('@/context/CleanSavarContext', () => ({
  useCleanSavar: () => ({
    session: mockSession,
    profile: mockSession?.profile ?? null,
    authReady: true,
    authModalOpen: false,
    authPromptReason: null,
    openAuthModal: mockOpenAuthModal,
    closeAuthModal: vi.fn(),
    applyAuthSession: mockApplyAuthSession,
    logout: vi.fn(),
    wards: SAVAR_WARDS_SEED,
    publicAnalytics: ANALYTICS_SEED,
    publicHotspots: [],
    isOfflinePreview: false,
    isLoadingPublic: false,
    publicError: null,
    refreshPublicData: mockRefreshPublicData,
    notifications: [],
    unreadNotificationCount: 0,
    refreshNotifications: vi.fn(),
    markAsRead: vi.fn(),
    announcement: '',
    announce: mockAnnounce,
  }),
}));

function buildSession(role: 'citizen' | 'partner'): AuthSession {
  return {
    accessToken: 'tok-abc',
    expiresAtIso: new Date(Date.now() + 3600_000).toISOString(),
    profile: {
      user: {
        id: 'aaaa1111-1111-4111-8111-111111111107',
        phone: '01715-883210',
        full_name: role === 'partner' ? 'সবুজ রিসাইক্লিং সাভার' : 'রাফি আহমেদ',
        role,
        ward_id: 5,
        is_verified: true,
        created_at: new Date().toISOString(),
      },
      vehicle_id: null,
      partner_id: role === 'partner' ? 'bbbb1111-1111-4111-8111-111111111101' : null,
      partner_name: role === 'partner' ? 'সবুজ রিসাইক্লিং সাভার' : null,
    },
  };
}

describe('Clean Savar interactive web workflows', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockSession = null;
  });

  it('validates required phone number and signs in via Firebase Google auth', async () => {
    const verified = buildSession('citizen');
    mockLoginWithFirebaseToken.mockResolvedValueOnce(verified);

    render(<OtpAuthPanel />);

    const nameInput = screen.getByLabelText(/আপনার পূর্ণ নাম/);
    const phoneInput = screen.getByLabelText(/মোবাইল নম্বর/);

    // Error is not shown before interaction
    expect(screen.queryByText(/সঠিক বাংলাদেশি মোবাইল নম্বর দিন/)).not.toBeInTheDocument();

    fireEvent.change(phoneInput, { target: { value: '123' } });
    fireEvent.blur(phoneInput);
    expect(screen.getByText(/সঠিক.*বাংলাদেশি মোবাইল নম্বর/)).toBeInTheDocument();

    fireEvent.change(nameInput, { target: { value: 'রাফি আহমেদ' } });
    fireEvent.click(screen.getByRole('button', { name: /Google দিয়ে সাইন-ইন/ }));

    await waitFor(() => {
      expect(mockLoginWithFirebaseToken).toHaveBeenCalledWith(
        expect.objectContaining({
          idToken: 'mock-google-id-token',
          fullName: 'রাফি আহমেদ',
        }),
      );
      expect(mockApplyAuthSession).toHaveBeenCalledWith(verified);
    });
  });

  it('supports recurring weekly pickup scheduling and displays tracking receipt', async () => {
    mockSession = buildSession('citizen');
    mockFetchPickups.mockResolvedValueOnce([]);
    mockCreatePickup.mockResolvedValueOnce({
      id: 'pk-1',
      tracking_code: 'CS-PK-09001',
      citizen_name: 'রাফি আহমেদ',
      citizen_phone: '01715-883210',
      ward_id: 5,
      ward_name_bn: 'ওয়ার্ড ০৫ — ব্যাংক টাউন ও পাকিজা',
      address_line: 'বাসা ১৪, রোড ২, ব্যাংক টাউন',
      landmark: '১নং গেট',
      waste_type: 'recyclable',
      slot: 'morning',
      schedule_type: 'recurring_weekly',
      preferred_day: 'monday',
      estimated_bags: 2,
      status: 'pending',
      lat: 23.847,
      lng: 90.259,
      assigned_vehicle_id: null,
      assigned_vehicle_code: null,
      notes: '',
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    });

    render(<PickupPage />);

    // Preferred day select stays hidden until recurring_weekly is chosen
    expect(screen.queryByLabelText(/প্রতি সপ্তাহে সংগ্রহের বার/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByLabelText(/সাপ্তাহিক নিয়মিত পিকআপ/));
    const daySelect = screen.getByLabelText(/প্রতি সপ্তাহে সংগ্রহের বার/);
    fireEvent.change(daySelect, { target: { value: 'monday' } });

    fireEvent.change(screen.getByLabelText(/বাসা \/ রোড ও মহল্লার ঠিকানা/), {
      target: { value: 'বাসা ১৪, রোড ২, ব্যাংক টাউন' },
    });
    fireEvent.change(screen.getByLabelText(/নিকটবর্তী পরিচিত স্থান/), {
      target: { value: '১নং গেট' },
    });

    fireEvent.click(screen.getByRole('button', { name: 'পিকআপ বুকিং নিশ্চিত করুন' }));

    await waitFor(() => {
      expect(mockCreatePickup).toHaveBeenCalledWith(
        expect.objectContaining({
          schedule_type: 'recurring_weekly',
          preferred_day: 'monday',
          address_line: 'বাসা ১৪, রোড ২, ব্যাংক টাউন',
        }),
      );
      expect(screen.getAllByText('CS-PK-09001').length).toBeGreaterThanOrEqual(1);
      expect(
        screen.getByRole('heading', { name: /পিকআপ অনুরোধ সফলভাবে গৃহীত হয়েছে/ }),
      ).toBeInTheDocument();
    });
  });

  it('enforces partner role access and supports empty state + lot claiming', async () => {
    mockSession = buildSession('citizen');
    render(<PartnerPage />);
    expect(
      screen.getByText(/শুধুমাত্র রিসাইক্লিং পার্টনার \/ পৌর অ্যাডমিন অ্যাকাউন্টের জন্য/),
    ).toBeInTheDocument();
  });

  it('renders partner lots, empty state when filtered out, and claim workflow', async () => {
    mockSession = buildSession('partner');
    const claimedLot: RecyclableLotRecord = {
      ...LOTS_SEED[0]!,
      status: 'claimed',
      claimed_partner_name: 'সবুজ রিসাইক্লিং সাভার',
    };
    mockFetchRecyclableLots.mockResolvedValueOnce(LOTS_SEED);
    mockClaimRecyclableLot.mockResolvedValueOnce(claimedLot);

    render(<PartnerPage />);

    await waitFor(() => {
      expect(screen.getByText('CS-LOT-00401')).toBeInTheDocument();
    });

    // Empty state via search filter
    const search = screen.getByPlaceholderText(/লট কোড বা হাব খুঁজুন/);
    fireEvent.change(search, { target: { value: 'NON-EXISTENT-LOT' } });
    expect(screen.getByText('কোনো রিসাইক্লিং লট পাওয়া যায়নি')).toBeInTheDocument();

    fireEvent.change(search, { target: { value: '' } });
    const claimButtons = screen.getAllByRole('button', { name: 'লট বুক করুন' });
    fireEvent.click(claimButtons[0]!);

    const confirmBtn = await screen.findByRole('button', {
      name: 'লট বুকিং নিশ্চিত করুন',
    });
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(mockClaimRecyclableLot).toHaveBeenCalledWith(
        LOTS_SEED[0]!.id,
        expect.any(String),
      );
      expect(mockAnnounce).toHaveBeenCalledWith(
        expect.stringContaining('CS-LOT-00401'),
      );
    });
  });

  it('renders clean login panel without clutter and validates mobile number on OTP submit', async () => {
    render(<OtpAuthPanel />);
    expect(screen.queryByText(/জরুরী নোটিশ: SMS OTP সাময়িক স্থগিত/)).not.toBeInTheDocument();
    expect(screen.queryByText(/যান্ত্রিক ত্রুটি/)).not.toBeInTheDocument();
    expect(screen.queryByText(/টেস্ট প্রি-ফিল/)).not.toBeInTheDocument();
    expect(screen.queryByText(/নিরাপদ Google অথেনটিকেশন নীতি/)).not.toBeInTheDocument();

    // Submitting OTP form with empty phone triggers validation error
    fireEvent.click(screen.getByRole('button', { name: /মোবাইলে OTP পাঠান/ }));
    await waitFor(() => {
      expect(screen.getAllByText(/সঠিক.*মোবাইল নম্বর/)[0]).toBeInTheDocument();
    });
  });

  it('never forwards client-selected roles when authenticating via Firebase Google sign-in', async () => {
    const verified = buildSession('citizen');
    mockLoginWithFirebaseToken.mockResolvedValueOnce(verified);

    render(<OtpAuthPanel initialRole="admin" />);

    fireEvent.change(screen.getByLabelText(/আপনার পূর্ণ নাম/), {
      target: { value: 'নাগরিক টেস্ট' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Google দিয়ে সাইন-ইন/ }));

    await waitFor(() => {
      expect(mockLoginWithFirebaseToken).toHaveBeenCalledWith(
        expect.not.objectContaining({
          role: 'admin',
        }),
      );
    });
  });

  it('renders deterministic Dhaka time during SSR and switches to relative time on client mount', () => {
    const ssrHtml = renderToString(<RelativeTimeBn isoDate="2026-11-12T01:42:00.000Z" />);
    expect(ssrHtml).toContain('১২/১১, ০৭:৪২');

    render(<RelativeTimeBn isoDate="2026-11-12T01:42:00.000Z" />);
    const timeEl = screen.getByText(/আগে|এইমাত্র/);
    expect(timeEl.tagName.toLowerCase()).toBe('time');
    expect(timeEl).toHaveAttribute('dateTime', '2026-11-12T01:42:00.000Z');
  });
});
