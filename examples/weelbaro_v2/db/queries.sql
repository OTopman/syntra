-- name: FindAvailableDrivers :many
SELECT u.id, u.first_name, u.last_name, u.phone, u.rating, u.city,
       v.id AS vehicle_id, v.make, v.model, v.plate_number, v.vehicle_type, v.seats
FROM users u
INNER JOIN vehicles v ON v.id = u.active_vehicle_id
WHERE u.role = 'driver'
  AND u.deleted_at IS NULL
  AND u.is_online = TRUE
  AND u.is_available = TRUE
  AND v.status = 'approved'
ORDER BY u.rating DESC
LIMIT :limit;

-- name: GetDailyDriverCommission :one
SELECT COALESCE(SUM(commission_kobo), 0) AS total_commission_kobo,
       COALESCE(SUM(vat_kobo), 0) AS total_vat_kobo,
       COUNT(id) AS settled_trips
FROM driver_settlements
WHERE driver_id = :driver_id
  AND settlement_date = :settlement_date
  AND status = 'success';

-- name: ListSearchingRideRequests :many
SELECT rr.id, rr.rider_id, rr.origin_address, rr.destination_address,
       rr.distance_km, rr.estimated_duration_sec, rr.amount_kobo, rr.discount_kobo,
       rr.payment_method, rr.expires_at_ms,
       u.first_name AS rider_first_name, u.last_name AS rider_last_name
FROM ride_requests rr
INNER JOIN users u ON u.id = rr.rider_id
WHERE rr.status = 'searching'
ORDER BY rr.created_at DESC
LIMIT :limit;

-- name: ListOpenSharedTrips :many
SELECT t.id, t.driver_id, t.vehicle_id, t.route_code, t.origin_address, t.destination_address,
       t.seats, t.seats_booked, t.distance_km, t.amount_per_seat_kobo, t.status,
       u.first_name AS driver_first_name, u.last_name AS driver_last_name, u.rating AS driver_rating,
       v.make, v.model, v.plate_number
FROM trips t
INNER JOIN users u ON u.id = t.driver_id
INNER JOIN vehicles v ON v.id = t.vehicle_id
WHERE t.category = 'shared'
  AND t.status = 'pending'
  AND t.origin_address ILIKE :origin_filter
ORDER BY t.created_at DESC
LIMIT :limit;

-- name: GetPlatformFinancialSummary :one
SELECT COUNT(id) AS settlement_count,
       COALESCE(SUM(gross_amount_kobo), 0) AS gross_volume_kobo,
       COALESCE(SUM(commission_kobo), 0) AS total_commission_kobo,
       COALESCE(SUM(vat_kobo), 0) AS total_vat_kobo,
       COALESCE(SUM(net_payout_kobo), 0) AS total_driver_payout_kobo
FROM driver_settlements
WHERE status = 'success';
