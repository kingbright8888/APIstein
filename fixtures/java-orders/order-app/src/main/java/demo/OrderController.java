package demo;

import org.springframework.web.bind.annotation.*;

/**
 * 订单接口。
 */
@RestController
@RequestMapping("/api/orders")
public class OrderController {

    /**
     * 提交订单。买家提交订单并返回 201，支持幂等防重。
     */
    @PostMapping
    @PreAuthorize("isAuthenticated()")
    public ResponseEntity<ApiResponse<OrderDto>> submit(@RequestHeader("Idempotency-Key") String key, @Valid @RequestBody CreateOrderRequest req) {
        return ResponseEntity.status(201).body(ApiResponse.ok(new OrderDto()));
    }

    @Operation(summary = "查询订单列表", description = "分页查询当前买家的订单")
    @GetMapping
    public ApiResponse<List<OrderDto>> list(@RequestParam(value = "page", defaultValue = "1") int page, @RequestParam(required = false) String status) {
        return ApiResponse.ok(List.of());
    }

    @GetMapping("/{orderId}")
    public OrderDto getDetail(@PathVariable("orderId") UUID orderId) { return null; }

    @PostMapping("/login:wechat")
    public ApiResponse<Map<String, Object>> loginWechat(@RequestBody Map<String, Object> body) {
        String code = (String) body.get("code");
        return ApiResponse.ok(Map.of());
    }
}