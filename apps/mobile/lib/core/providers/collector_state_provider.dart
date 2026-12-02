import 'dart:async';

import 'package:clean_savar_core/clean_savar_core.dart' as core;
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../constants/savar_seed_data.dart';
import '../models/route_stop.dart';
import '../services/device_services.dart';
import '../services/offline_sync_service.dart';

class CollectorState {
  const CollectorState({
    required this.workerName,
    required this.vehicleCode,
    required this.routeLabel,
    required this.isOnDuty,
    required this.isNetworkOnline,
    required this.pendingSyncCount,
    required this.stops,
    this.vehicleId,
  });

  final String workerName;
  final String vehicleCode;
  final String routeLabel;
  final bool isOnDuty;
  final bool isNetworkOnline;
  final int pendingSyncCount;
  final List<RouteStop> stops;
  final String? vehicleId;

  int get completedCount => stops.where((stop) => stop.isCompleted).length;

  double get totalCollectedKg => stops.fold<double>(
        0.0,
        (sum, stop) => sum + (stop.isCompleted ? (stop.weightKg ?? 0.0) : 0.0),
      );

  CollectorState copyWith({
    String? workerName,
    String? vehicleCode,
    String? routeLabel,
    bool? isOnDuty,
    bool? isNetworkOnline,
    int? pendingSyncCount,
    List<RouteStop>? stops,
    String? vehicleId,
  }) {
    return CollectorState(
      workerName: workerName ?? this.workerName,
      vehicleCode: vehicleCode ?? this.vehicleCode,
      routeLabel: routeLabel ?? this.routeLabel,
      isOnDuty: isOnDuty ?? this.isOnDuty,
      isNetworkOnline: isNetworkOnline ?? this.isNetworkOnline,
      pendingSyncCount: pendingSyncCount ?? this.pendingSyncCount,
      stops: stops ?? this.stops,
      vehicleId: vehicleId ?? this.vehicleId,
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'workerName': workerName,
      'vehicleCode': vehicleCode,
      'routeLabel': routeLabel,
      'isOnDuty': isOnDuty,
      'isNetworkOnline': isNetworkOnline,
      'pendingSyncCount': pendingSyncCount,
      'vehicleId': vehicleId,
      'stops': stops.map((s) => s.toJson()).toList(),
    };
  }
}

class CollectorStateNotifier extends Notifier<CollectorState> {
  bool _hydrated = false;

  core.CleanSavarApiClient get _api => ref.read(apiClientProvider);
  OfflineSyncStore get _store => ref.read(offlineSyncStoreProvider);
  DeviceLocationService get _location => ref.read(deviceLocationServiceProvider);

  @override
  CollectorState build() {
    if (!_hydrated) {
      _hydrated = true;
      Future.microtask(_hydrateFromStorageAndServer);
    }
    return const CollectorState(
      workerName: kDebugMode ? 'মোঃ আলমগীর (ডেমো)' : 'পরিচ্ছন্নতাকর্মী',
      vehicleCode: kDebugMode ? 'SV-VAN-04' : '—',
      routeLabel: kDebugMode
          ? 'ওয়ার্ড ০৫ — ব্যাংক টাউন ও পাকিজা এলাকা'
          : 'অ্যাসাইন করা রুট লোড হচ্ছে...',
      isOnDuty: false,
      isNetworkOnline: true,
      pendingSyncCount: 0,
      stops: kDebugMode ? SavarSeedData.initialRouteStops : [],
    );
  }

  Future<void> _hydrateFromStorageAndServer() async {
    final saved = await _store.readJsonMap(OfflineSyncStore.collectorStateKey);
    final queuedCount = (await _store.loadSyncQueue())
        .where((a) => a.type == 'collector_complete')
        .length;
    if (saved != null) {
      try {
        final stops = (saved['stops'] as List<dynamic>?)
                ?.map((e) => RouteStop.fromJson(Map<String, dynamic>.from(e as Map)))
                .toList() ??
            state.stops;
        state = state.copyWith(
          workerName: (saved['workerName'] as String?) ?? state.workerName,
          vehicleCode: (saved['vehicleCode'] as String?) ?? state.vehicleCode,
          routeLabel: (saved['routeLabel'] as String?) ?? state.routeLabel,
          isOnDuty: (saved['isOnDuty'] as bool?) ?? state.isOnDuty,
          isNetworkOnline:
              (saved['isNetworkOnline'] as bool?) ?? state.isNetworkOnline,
          pendingSyncCount: queuedCount,
          vehicleId: saved['vehicleId'] as String?,
          stops: stops,
        );
      } catch (_) {}
    } else if (queuedCount > 0) {
      state = state.copyWith(pendingSyncCount: queuedCount);
    }

    if (state.isNetworkOnline) {
      await _refreshAssignedStops();
    }
  }

  Future<void> _persist() async {
    await _store.writeJsonMap(OfflineSyncStore.collectorStateKey, state.toJson());
  }

  Future<void> refreshFromServer() async {
    if (state.isNetworkOnline) {
      await _refreshAssignedStops();
    }
  }

  /// Populates realistic Savar collector route data for offline Demo Preview.
  void loadDemoSample() {
    state = state.copyWith(
      workerName: 'মোঃ আলমগীর (ডেমো)',
      vehicleCode: 'SV-VAN-04',
      routeLabel: 'ওয়ার্ড ০৫ — ব্যাংক টাউন ও পাকিজা এলাকা',
      stops: state.stops.isNotEmpty ? state.stops : _demoRouteStops,
    );
  }

  static const List<RouteStop> _demoRouteStops = [
    RouteStop(
      id: 'demo-stop-1',
      houseNumber: 'বাসা ১৪',
      roadName: 'রোড ৩, ব্যাংক টাউন',
      areaLabel: 'ওয়ার্ড ০৫ — ব্যাংক টাউন ও পাকিজা এলাকা',
      residentName: 'রাফি আহমেদ',
      residentPhone: '01715-883210',
      expectedQrCode: 'SV-W05-H14',
    ),
  ];

  Future<void> resetOnLogout() async {
    state = const CollectorState(
      workerName: 'পরিচ্ছন্নতাকর্মী',
      vehicleCode: '—',
      routeLabel: 'অ্যাসাইন করা রুট লোড হচ্ছে...',
      isOnDuty: false,
      isNetworkOnline: true,
      pendingSyncCount: 0,
      stops: [],
    );
    await _persist();
  }

  Future<void> _refreshAssignedStops() async {
    try {
      if (_api.authToken == null) {
        final auth = await _store.readJsonMap(OfflineSyncStore.authSessionKey);
        if (auth != null &&
            auth['token'] is String &&
            (auth['token'] as String).isNotEmpty) {
          _api.setAuthToken(auth['token'] as String);
        }
      }
      if (_api.authToken == null) {
        return;
      }

      var workerName = state.workerName;
      var vehicleCode = state.vehicleCode;
      var routeLabel = state.routeLabel;
      var vehicleId = state.vehicleId;

      try {
        final vehicles = await _api.fetchVehicles();
        if (vehicles.isNotEmpty) {
          final v = vehicles.first;
          vehicleId = v.id;
          if (v.code.isNotEmpty) vehicleCode = v.code;
          if (v.driverNameBn.isNotEmpty) workerName = v.driverNameBn;
          final ward = core.savarWardsSeed.where((w) => w.id == v.wardId);
          if (ward.isNotEmpty) {
            routeLabel = '${ward.first.nameBn} — ${ward.first.zoneLabelBn}';
          }
        }
      } catch (_) {
        // Vehicles endpoint is restricted to collector; ignore for citizen debug sessions.
      }

      final pickups = await _api.fetchPickups();
      List<core.DumpReportItem> reports = const [];
      try {
        reports = await _api.fetchReports();
      } catch (_) {}

      final existingById = {for (final s in state.stops) s.id: s};
      final serverStops = <RouteStop>[
        ...pickups.map(RouteStop.fromCorePickup),
        ...reports
            .where((r) => r.status == 'dispatched' || r.status == 'verified')
            .map(RouteStop.fromCoreDumpReport),
      ];

      final newServerStops = serverStops
          .where((s) => !existingById.containsKey(s.id))
          .toList(growable: false);

      final refreshedExisting = [
        for (final stop in state.stops)
          if (existingById[stop.id] != null && stop.syncedToServer)
            serverStops.firstWhere(
              (s) => s.id == stop.id,
              orElse: () => stop,
            )
          else
            stop,
      ];

      state = state.copyWith(
        workerName: workerName,
        vehicleCode: vehicleCode,
        routeLabel: routeLabel,
        vehicleId: vehicleId,
        stops: [...newServerStops, ...refreshedExisting],
      );
      await _persist();
    } catch (_) {
      // Retain cached/seed route when backend is offline
    }
  }

  void toggleDuty() {
    final nextDuty = !state.isOnDuty;
    state = state.copyWith(isOnDuty: nextDuty);
    unawaited(_persist());
    if (nextDuty && state.isNetworkOnline) {
      unawaited(_pingVehicleLocation());
    }
  }

  Future<void> _pingVehicleLocation() async {
    final fix = await _location.getCurrentLocation();
    if (fix == null) return;
    final vehicleId = state.vehicleId ?? state.vehicleCode;
    try {
      await _api.pingVehicleLocation(vehicleId, fix.lat, fix.lng);
    } catch (_) {}
  }

  void toggleNetworkOnline() {
    final nextOnline = !state.isNetworkOnline;
    state = state.copyWith(isNetworkOnline: nextOnline);
    unawaited(_persist());
    if (nextOnline && state.pendingSyncCount > 0) {
      unawaited(syncPendingRecords());
    }
  }

  void verifyStopQr(String stopId) {
    final updated = [
      for (final stop in state.stops)
        if (stop.id == stopId) stop.copyWith(qrVerified: true) else stop,
    ];
    state = state.copyWith(stops: updated);
    unawaited(_persist());
  }

  void updateStopWeight(String stopId, double? weightKg) {
    final updated = [
      for (final stop in state.stops)
        if (stop.id == stopId) stop.copyWith(weightKg: weightKg) else stop,
    ];
    state = state.copyWith(stops: updated);
    unawaited(_persist());
  }

  void completeStop(String stopId, {required double weightKg}) {
    final online = state.isNetworkOnline;
    final idempotencyKey =
        'collect-$stopId-${DateTime.now().microsecondsSinceEpoch}';
    var newlyQueued = false;
    RouteStop? targetStop;
    final updated = <RouteStop>[];

    for (final stop in state.stops) {
      if (stop.id == stopId) {
        if (!stop.isCompleted && !online) {
          newlyQueued = true;
        }
        final next = stop.copyWith(
          isCompleted: true,
          weightKg: weightKg,
          completedAtLabel: 'এইমাত্র সম্পন্ন',
          syncedToServer: online,
          idempotencyKey: idempotencyKey,
        );
        targetStop = next;
        updated.add(next);
      } else {
        updated.add(stop);
      }
    }

    state = state.copyWith(
      stops: updated,
      pendingSyncCount:
          newlyQueued ? state.pendingSyncCount + 1 : state.pendingSyncCount,
    );

    if (targetStop != null) {
      unawaited(_persistAndPushCompletion(targetStop, weightKg, idempotencyKey));
    }
  }

  Future<void> _persistAndPushCompletion(
    RouteStop stop,
    double weightKg,
    String idempotencyKey,
  ) async {
    await _persist();

    final isServerUuid = RegExp(
      r'^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$',
    ).hasMatch(stop.id);

    if (state.isNetworkOnline) {
      if (!isServerUuid) {
        return;
      }
      try {
        await _api.completeCollectorTask(
          id: stop.id,
          weightKg: weightKg,
          idempotencyKey: idempotencyKey,
          qrVerified: stop.qrVerified,
          taskKind: stop.taskKind,
        );
        return;
      } catch (_) {}
    }

    final action = PendingSyncAction(
      id: idempotencyKey,
      type: 'collector_complete',
      createdAtIso: DateTime.now().toIso8601String(),
      payload: {
        'stopId': stop.id,
        'weightKg': weightKg,
        'qrVerified': stop.qrVerified,
        'taskKind': stop.taskKind,
      },
    );
    final queue = await _store.enqueue(action);
    final collectorCount = queue.where((a) => a.type == 'collector_complete').length;
    state = state.copyWith(
      stops: [
        for (final s in state.stops)
          if (s.id == stop.id) s.copyWith(syncedToServer: false) else s,
      ],
      pendingSyncCount: collectorCount,
    );
    await _persist();
  }

  void reopenStop(String stopId) {
    final updated = [
      for (final stop in state.stops)
        if (stop.id == stopId) stop.copyWith(isCompleted: false) else stop,
    ];
    state = state.copyWith(stops: updated);
    unawaited(_persist());
  }

  Future<bool> syncPendingRecords() async {
    if (!state.isNetworkOnline) {
      return false;
    }

    final res = await _store.flushQueue(_api);
    final remainingCollectorCount = (await _store.loadSyncQueue())
        .where((a) => a.type == 'collector_complete')
        .length;
    final updated = [
      for (final stop in state.stops)
        (res.remainingCount == 0 && !stop.syncedToServer)
            ? stop.copyWith(syncedToServer: true)
            : stop,
    ];

    state = state.copyWith(
      stops: updated,
      pendingSyncCount: remainingCollectorCount,
    );
    await _persist();
    return remainingCollectorCount == 0;
  }
}

final collectorStateProvider =
    NotifierProvider<CollectorStateNotifier, CollectorState>(
  CollectorStateNotifier.new,
);
