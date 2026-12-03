require 'rack'
require 'json'
module OrderDesk
  class App
    def initialize(service)
      @service = service
    end
    def call(env)
      request = Rack::Request.new(env)
      result = case [request.request_method, request.path_info]
      when ['GET', '/api/health'] then [200, { 'status' => 'ok' }]
      when ['GET', '/api/orders'] then [200, @service.list]
      when ['POST', '/api/orders']
        body = request.body.read(1_048_577)
        raise ArgumentError, 'Body too large' if body.bytesize > 1_048_576
        payload = JSON.parse(body)
        raise ArgumentError, 'Object required' unless payload.is_a?(Hash)
        [201, @service.create(payload)]
      else [404, { 'error' => 'Not found' }]
      end
      response(*result)
    rescue JSON::ParserError, ArgumentError, KeyError, TypeError
      response(400, { 'error' => 'Invalid order' })
    rescue IOError, SystemCallError
      response(500, { 'error' => 'Storage unavailable' })
    end
    private
    def response(status, body)
      [status, { 'Content-Type' => 'application/json' }, [JSON.generate(body)]]
    end
  end
end
